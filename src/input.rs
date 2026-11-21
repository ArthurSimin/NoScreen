use std::{
    collections::BTreeSet,
    os::fd::{AsRawFd, OwnedFd},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use ashpd::desktop::{
    PersistMode, Session,
    remote_desktop::{DeviceType, KeyState, RemoteDesktop},
    screencast::{CursorMode, Screencast, SourceType},
};
use futures_lite::future::{block_on, race};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output, wl_pointer, wl_registry},
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;
use x11rb::{
    connection::Connection as _,
    protocol::{randr::ConnectionExt as _, xproto, xtest::ConnectionExt as _},
    rust_connection::RustConnection,
};

use crate::capture::{Mode, is_wayland};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Absolute { x: u16, y: u16 },
    Relative { x: f64, y: f64 },
    Button { code: u16, pressed: bool },
    Scroll { x: f64, y: f64 },
    Key { code: u16, pressed: bool },
    Reset,
}

pub struct Input {
    backend: Backend,
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u16>,
}

enum Backend {
    Plasma(PlasmaInput),
    X11(Box<X11Input>),
    Portal(PortalInput),
}

impl Input {
    pub fn new(mode: Mode) -> Result<Self> {
        ensure!(
            mode != Mode::Test,
            "Remote controls require a desktop source."
        );
        let backend = if is_wayland() {
            Backend::Plasma(PlasmaInput::open(mode)?)
        } else {
            Backend::X11(Box::new(X11Input::open(mode)?))
        };
        Ok(Self::with_backend(backend))
    }

    pub fn start_portal(mode: Mode, stop: &AtomicBool) -> Result<(Self, OwnedFd, u32)> {
        let (backend, fd) = PortalInput::open(mode, stop)?;
        let node = backend.node;
        Ok((Self::with_backend(Backend::Portal(backend)), fd, node))
    }

    pub fn size(&mut self) -> Result<(u32, u32)> {
        let bounds = match &mut self.backend {
            Backend::Plasma(input) => {
                input.refresh_outputs()?;
                input.bounds()?
            }
            Backend::X11(input) => input.bounds,
            Backend::Portal(input) => input.bounds,
        };
        Ok((bounds.width as u32, bounds.height as u32))
    }

    fn with_backend(backend: Backend) -> Self {
        Self {
            backend,
            keys: BTreeSet::new(),
            buttons: BTreeSet::new(),
        }
    }

    pub fn apply(&mut self, event: Event) -> Result<()> {
        let held = match event {
            Event::Key { code, pressed } => {
                ensure!((1..=0x2ff).contains(&code), "Invalid evdev key code.");
                Some((&mut self.keys, code, pressed))
            }
            Event::Button { code, pressed } => {
                ensure!((272..=276).contains(&code), "Invalid evdev button code.");
                Some((&mut self.buttons, code, pressed))
            }
            Event::Relative { x, y } | Event::Scroll { x, y } => {
                ensure!(x.is_finite() && y.is_finite(), "Invalid input delta.");
                None
            }
            Event::Absolute { .. } => None,
            Event::Reset => return self.reset(),
        };
        if let Some((held, code, pressed)) = held {
            if pressed && !held.insert(code) || !pressed && !held.contains(&code) {
                return Ok(());
            }
            self.backend.apply(event)?;
            if !pressed {
                held.remove(&code);
            }
            Ok(())
        } else {
            self.backend.apply(event)
        }
    }

    fn reset(&mut self) -> Result<()> {
        let mut failure = None;
        for (held, release) in [
            (&mut self.buttons, button_release as fn(u16) -> Event),
            (&mut self.keys, key_release),
        ] {
            held.retain(|&code| match self.backend.apply(release(code)) {
                Ok(()) => false,
                Err(error) => {
                    failure.get_or_insert(error);
                    true
                }
            });
        }
        self.backend.apply(Event::Reset)?;
        failure.map_or(Ok(()), Err)
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.reset();
    }
}

fn button_release(code: u16) -> Event {
    Event::Button {
        code,
        pressed: false,
    }
}

fn key_release(code: u16) -> Event {
    Event::Key {
        code,
        pressed: false,
    }
}

impl Backend {
    fn apply(&mut self, event: Event) -> Result<()> {
        match self {
            Self::Plasma(input) => input.apply(event),
            Self::X11(input) => input.apply(event),
            Self::Portal(input) => input.apply(event),
        }
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Bounds {
    fn new(x: i32, y: i32, width: i32, height: i32) -> Result<Self> {
        ensure!(width > 0 && height > 0, "Invalid remote output dimensions.");
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }

    fn point(self, x: u16, y: u16) -> (f64, f64) {
        let fraction = |value| f64::from(value) / f64::from(u16::MAX);
        (
            f64::from(self.x) + fraction(x) * f64::from(self.width - 1),
            f64::from(self.y) + fraction(y) * f64::from(self.height - 1),
        )
    }
}

struct PlasmaInput {
    queue: EventQueue<PlasmaOutputs>,
    outputs: PlasmaOutputs,
    fake_input: OrgKdeKwinFakeInput,
    output_id: u32,
}

#[derive(Default)]
struct PlasmaOutputs(Vec<PlasmaOutput>);

#[derive(Default)]
struct PlasmaOutput {
    id: u32,
    name: Option<String>,
    origin: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for PlasmaOutputs {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::GlobalRemove { name } = event {
            state.0.retain(|entry| entry.id != name);
        }
    }
}

delegate_noop!(PlasmaOutputs: ignore OrgKdeKwinFakeInput);
delegate_noop!(PlasmaOutputs: ignore ZxdgOutputManagerV1);

impl Dispatch<wl_output::WlOutput, u32> for PlasmaOutputs {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(output) = state.0.iter_mut().find(|entry| entry.id == *id)
        {
            output.name = Some(name);
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for PlasmaOutputs {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(output) = state.0.iter_mut().find(|entry| entry.id == *id) {
            match event {
                zxdg_output_v1::Event::Name { name } => output.name = Some(name),
                zxdg_output_v1::Event::LogicalPosition { x, y } => output.origin = Some((x, y)),
                zxdg_output_v1::Event::LogicalSize { width, height } => {
                    output.size = Some((width, height));
                }
                _ => {}
            }
        }
    }
}

impl PlasmaInput {
    fn open(mode: Mode) -> Result<Self> {
        let connection = Connection::connect_to_env().context("Connect to the Wayland session")?;
        let (globals, mut queue) = registry_queue_init(&connection)?;
        let handle = queue.handle();
        let fake_input: OrgKdeKwinFakeInput = globals
            .bind(&handle, 4..=5, ())
            .context("KWin could not provide pointer and keyboard controls")?;
        let manager: ZxdgOutputManagerV1 = globals
            .bind(&handle, 1..=3, ())
            .context("KWin could not provide logical monitor coordinates")?;
        let mut outputs = PlasmaOutputs::default();
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                let id = global.name;
                let output: wl_output::WlOutput =
                    globals
                        .registry()
                        .bind(id, global.version.min(4), &handle, id);
                manager.get_xdg_output(&output, &handle, id);
                outputs.0.push(PlasmaOutput {
                    id,
                    ..Default::default()
                });
            }
        }
        queue.roundtrip(&mut outputs)?;

        let target = if mode == Mode::Extend {
            outputs
                .0
                .iter()
                .find(|entry| entry.name.as_deref() == Some("Virtual-NoScreen"))
        } else {
            // Mirror capture also uses the first output advertised by KWin.
            outputs.0.first()
        }
        .context("KWin did not publish the shared output")?;

        let output_id = target.id;
        let input = Self {
            queue,
            outputs,
            fake_input,
            output_id,
        };
        input.bounds()?;
        input.fake_input.authenticate(
            "NoScreen".to_owned(),
            "The host enabled controls for the paired Android display.".to_owned(),
        );
        input.queue.flush()?;
        Ok(input)
    }

    fn bounds(&self) -> Result<Bounds> {
        let output = self
            .outputs
            .0
            .iter()
            .find(|entry| entry.id == self.output_id)
            .context("KWin removed the shared output")?;
        let (x, y) = output.origin.context("Missing KWin output position")?;
        let (width, height) = output.size.context("Missing KWin output size")?;
        Bounds::new(x, y, width, height)
    }

    fn refresh_outputs(&mut self) -> Result<()> {
        self.queue.dispatch_pending(&mut self.outputs)?;
        if let Some(guard) = self.queue.prepare_read() {
            let mut fd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // The read guard keeps the Wayland connection fd alive.
            let ready = unsafe { libc::poll(&mut fd, 1, 0) };
            if ready > 0 {
                guard.read()?;
                self.queue.dispatch_pending(&mut self.outputs)?;
            } else if ready < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error.into());
                }
            }
        }
        Ok(())
    }

    fn apply(&mut self, event: Event) -> Result<()> {
        let delta = |value: f64| value.clamp(-32768.0, 32767.0);
        match event {
            Event::Absolute { x, y } => {
                self.refresh_outputs()?;
                let (x, y) = self.bounds()?.point(x, y);
                self.fake_input.pointer_motion_absolute(x, y);
            }
            Event::Relative { x, y } => self.fake_input.pointer_motion(delta(x), delta(y)),
            Event::Button { code, pressed } => self.fake_input.button(code.into(), pressed.into()),
            Event::Key { code, pressed } => {
                self.fake_input.keyboard_key(code.into(), pressed.into())
            }
            Event::Scroll { x, y } => {
                if x != 0.0 {
                    self.fake_input
                        .axis(wl_pointer::Axis::HorizontalScroll.into(), delta(x));
                }
                if y != 0.0 {
                    self.fake_input
                        .axis(wl_pointer::Axis::VerticalScroll.into(), delta(y));
                }
            }
            Event::Reset => {}
        }
        self.queue.flush()?;
        Ok(())
    }
}

impl Drop for PlasmaInput {
    fn drop(&mut self) {
        if self.fake_input.version() >= 5 {
            self.fake_input.destroy();
        }
        let _ = self.queue.flush();
    }
}

struct X11Input {
    connection: RustConnection,
    root: xproto::Window,
    bounds: Bounds,
    relative: (f64, f64),
    scroll: (f64, f64),
}

impl X11Input {
    fn open(mode: Mode) -> Result<Self> {
        let (connection, screen) = x11rb::connect(None).context("Open the X11 display")?;
        let screen = &connection.setup().roots[screen];
        let root = screen.root;
        connection
            .xtest_get_version(2, 2)?
            .reply()
            .context("X11 XTEST controls are unavailable")?;
        let bounds = if mode == Mode::Extend {
            let name = std::env::var("NOSCREEN_X11_OUTPUT")
                .context("Set NOSCREEN_X11_OUTPUT to an active RandR extension output")?;
            Self::monitor_bounds(&connection, root, &name)?
        } else {
            Bounds::new(
                0,
                0,
                screen.width_in_pixels.into(),
                screen.height_in_pixels.into(),
            )?
        };
        Ok(Self {
            connection,
            root,
            bounds,
            relative: (0.0, 0.0),
            scroll: (0.0, 0.0),
        })
    }

    fn monitor_bounds(
        connection: &RustConnection,
        root: xproto::Window,
        name: &str,
    ) -> Result<Bounds> {
        let monitors = connection.randr_get_monitors(root, true)?.reply()?.monitors;
        for monitor in monitors {
            for output in monitor.outputs {
                let output = connection
                    .randr_get_output_info(output, x11rb::CURRENT_TIME)?
                    .reply()?;
                if output.name == name.as_bytes() {
                    return Bounds::new(
                        monitor.x.into(),
                        monitor.y.into(),
                        monitor.width.into(),
                        monitor.height.into(),
                    );
                }
            }
        }
        bail!("X11 output {name} is not active.")
    }

    fn apply(&mut self, event: Event) -> Result<()> {
        let connection = &self.connection;
        let motion = |relative, root, x, y| {
            connection.xtest_fake_input(
                xproto::MOTION_NOTIFY_EVENT,
                relative,
                x11rb::CURRENT_TIME,
                root,
                x,
                y,
                0,
            )
        };
        let button = |detail, pressed| {
            let kind = if pressed {
                xproto::BUTTON_PRESS_EVENT
            } else {
                xproto::BUTTON_RELEASE_EVENT
            };
            connection.xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, x11rb::NONE, 0, 0, 0)
        };
        match event {
            Event::Absolute { x, y } => {
                let (x, y) = self.bounds.point(x, y);
                motion(0, self.root, x.round() as i16, y.round() as i16)?.ignore_error();
            }
            Event::Relative { x, y } => {
                let dx = relative_motion(&mut self.relative.0, x);
                let dy = relative_motion(&mut self.relative.1, y);
                if dx != 0 || dy != 0 {
                    motion(1, x11rb::NONE, dx, dy)?.ignore_error();
                }
            }
            Event::Button { code, pressed } => {
                let detail = [1, 3, 2, 8, 9][usize::from(code - 272)];
                button(detail, pressed)?.check()?;
            }
            Event::Key { code, pressed } => {
                // The Xorg evdev keymap adds eight to each Linux input key code.
                let keycode = code + 8;
                let setup = connection.setup();
                if !(u16::from(setup.min_keycode)..=u16::from(setup.max_keycode)).contains(&keycode)
                {
                    return Ok(());
                }
                let kind = if pressed {
                    xproto::KEY_PRESS_EVENT
                } else {
                    xproto::KEY_RELEASE_EVENT
                };
                connection
                    .xtest_fake_input(
                        kind,
                        keycode as u8,
                        x11rb::CURRENT_TIME,
                        x11rb::NONE,
                        0,
                        0,
                        0,
                    )?
                    .check()?;
            }
            Event::Scroll { x, y } => {
                let dx = scroll_ticks(&mut self.scroll.0, x);
                let dy = scroll_ticks(&mut self.scroll.1, y);
                for (ticks, negative, positive) in [(dy, 4, 5), (dx, 6, 7)] {
                    let detail = if ticks < 0 { negative } else { positive };
                    for _ in 0..ticks.unsigned_abs() {
                        button(detail, true)?.ignore_error();
                        button(detail, false)?.ignore_error();
                    }
                }
            }
            Event::Reset => {
                self.relative = (0.0, 0.0);
                self.scroll = (0.0, 0.0);
            }
        }
        connection.flush()?;
        Ok(())
    }
}

fn relative_motion(remainder: &mut f64, delta: f64) -> i16 {
    let total = *remainder + delta.clamp(f64::from(i16::MIN), f64::from(i16::MAX));
    let pixels = total.trunc();
    *remainder = total - pixels;
    pixels as i16
}

fn scroll_ticks(remainder: &mut f64, pixels: f64) -> i32 {
    // X11 core wheel events are discrete. Preserve sub-step motion across packets.
    const PIXELS_PER_NOTCH: f64 = 15.0;
    const NOTCH_LIMIT: f64 = 32.0;
    let total = *remainder + (pixels / PIXELS_PER_NOTCH).clamp(-NOTCH_LIMIT, NOTCH_LIMIT);
    let steps = total.trunc();
    *remainder = total - steps;
    steps as i32
}

struct PortalInput {
    portal: RemoteDesktop<'static>,
    session: Session<'static, RemoteDesktop<'static>>,
    node: u32,
    bounds: Bounds,
    scrolling: bool,
    failed: bool,
}

impl PortalInput {
    fn open(mode: Mode, stop: &AtomicBool) -> Result<(Self, OwnedFd)> {
        let source = match mode {
            Mode::Mirror => SourceType::Monitor,
            Mode::Extend => SourceType::Virtual,
            Mode::Test => bail!("Remote controls require a desktop source."),
        };
        block_on(async {
            let portal = RemoteDesktop::new()
                .await
                .context("Open the Wayland RemoteDesktop portal")?;
            let screencast = Screencast::new()
                .await
                .context("Open the Wayland ScreenCast portal")?;
            ensure!(
                screencast.available_source_types().await?.contains(source),
                "This compositor cannot share the selected display mode."
            );
            let devices = DeviceType::Keyboard | DeviceType::Pointer;
            ensure!(
                portal.available_device_types().await?.contains(devices),
                "This compositor cannot share both pointer and keyboard controls."
            );
            let cursor = if screencast
                .available_cursor_modes()
                .await
                .is_ok_and(|modes| modes.contains(CursorMode::Embedded))
            {
                CursorMode::Embedded
            } else {
                CursorMode::Hidden
            };
            let session = portal.create_session().await?;
            let result = race(
                async {
                    portal
                        .select_devices(&session, devices, None, PersistMode::DoNot)
                        .await?
                        .response()?;
                    screencast
                        .select_sources(
                            &session,
                            cursor,
                            source.into(),
                            false,
                            None,
                            PersistMode::DoNot,
                        )
                        .await?
                        .response()?;
                    let response = portal.start(&session, None).await?.response()?;
                    ensure!(
                        response.devices().contains(devices),
                        "The host did not share pointer and keyboard controls."
                    );
                    let stream = response
                        .streams()
                        .and_then(|streams| streams.first())
                        .context(
                            "The host did not share a display through the RemoteDesktop portal",
                        )?;
                    let (width, height) = stream
                        .size()
                        .context("The portal did not return logical display dimensions")?;
                    let bounds = Bounds::new(0, 0, width, height)?;
                    let fd = screencast.open_pipe_wire_remote(&session).await?;
                    Ok((stream.pipe_wire_node_id(), bounds, fd))
                },
                async {
                    while !stop.load(Ordering::Relaxed) {
                        async_io::Timer::after(Duration::from_millis(100)).await;
                    }
                    bail!("Display setup cancelled.")
                },
            )
            .await;
            match result {
                Ok((node, bounds, fd)) => Ok((
                    Self {
                        portal,
                        session,
                        node,
                        bounds,
                        scrolling: false,
                        failed: false,
                    },
                    fd,
                )),
                Err(error) => {
                    Self::close(&session).await;
                    Err(error).context("Share a display and controls in the Wayland dialog")
                }
            }
        })
    }

    fn apply(&mut self, event: Event) -> Result<()> {
        ensure!(
            !self.failed,
            "The RemoteDesktop portal stopped accepting input."
        );
        let portal = &self.portal;
        let session = &self.session;
        let state = |pressed| {
            if pressed {
                KeyState::Pressed
            } else {
                KeyState::Released
            }
        };
        let result = block_on(race(
            async {
                match event {
                    Event::Absolute { x, y } => {
                        let (x, y) = self.bounds.point(x, y);
                        portal
                            .notify_pointer_motion_absolute(session, self.node, x, y)
                            .await?;
                    }
                    Event::Relative { x, y } => portal.notify_pointer_motion(session, x, y).await?,
                    Event::Button { code, pressed } => {
                        portal
                            .notify_pointer_button(session, code.into(), state(pressed))
                            .await?;
                    }
                    Event::Scroll { x, y } => {
                        let finish = x == 0.0 && y == 0.0;
                        if !finish || self.scrolling {
                            portal.notify_pointer_axis(session, x, y, finish).await?;
                        }
                    }
                    Event::Key { code, pressed } => {
                        portal
                            .notify_keyboard_keycode(session, code.into(), state(pressed))
                            .await?;
                    }
                    Event::Reset if self.scrolling => {
                        portal.notify_pointer_axis(session, 0.0, 0.0, true).await?;
                    }
                    Event::Reset => {}
                }
                Ok(())
            },
            async {
                async_io::Timer::after(Duration::from_millis(500)).await;
                bail!("RemoteDesktop portal input timed out.")
            },
        ));
        self.failed = result.is_err();
        match event {
            Event::Scroll { x, y } => self.scrolling = x != 0.0 || y != 0.0,
            Event::Reset => self.scrolling = false,
            _ => {}
        }
        result
    }

    async fn close(session: &Session<'_, RemoteDesktop<'_>>) {
        race(
            async {
                let _ = session.close().await;
            },
            async {
                async_io::Timer::after(Duration::from_millis(500)).await;
            },
        )
        .await;
    }
}

impl Drop for PortalInput {
    fn drop(&mut self) {
        block_on(Self::close(&self.session));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::ConnectionExt as _;

    #[test]
    fn normalized_coordinates_stay_inside_offset_output() {
        let bounds = Bounds::new(-400, 20, 800, 600).unwrap();
        assert_eq!(bounds.point(0, 0), (-400.0, 20.0));
        assert_eq!(bounds.point(u16::MAX, u16::MAX), (399.0, 619.0));
    }

    #[test]
    #[ignore = "run with xvfb-run to isolate injected input"]
    fn xtest_moves_the_pointer_and_releases_held_input() {
        let (display, screen) = x11rb::connect(None).unwrap();
        let root = display.setup().roots[screen].root;
        let mut input = Input::new(Mode::Mirror).unwrap();
        input.apply(Event::Absolute { x: 0, y: 0 }).unwrap();
        input.apply(Event::Relative { x: 12.0, y: 19.0 }).unwrap();
        input
            .apply(Event::Button {
                code: 272,
                pressed: true,
            })
            .unwrap();
        input
            .apply(Event::Key {
                code: 30,
                pressed: true,
            })
            .unwrap();

        let pointer = display.query_pointer(root).unwrap().reply().unwrap();
        assert_eq!((pointer.root_x, pointer.root_y), (12, 19));
        assert!(u16::from(pointer.mask) & 0x100 != 0);
        let key_down = |keymap: [u8; 32]| keymap[38 / 8] & (1 << (38 % 8)) != 0;
        assert!(key_down(
            display.query_keymap().unwrap().reply().unwrap().keys
        ));
        drop(input);

        let pointer = display.query_pointer(root).unwrap().reply().unwrap();
        assert_eq!(u16::from(pointer.mask) & 0x100, 0);
        assert!(!key_down(
            display.query_keymap().unwrap().reply().unwrap().keys
        ));
    }
}
