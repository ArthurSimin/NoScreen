use std::{
    os::fd::{AsRawFd, OwnedFd},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output, wl_registry},
};
use wayland_protocols_plasma::screencast::v1::client::{
    zkde_screencast_stream_unstable_v1::{Event, ZkdeScreencastStreamUnstableV1},
    zkde_screencast_unstable_v1::{Pointer, ZkdeScreencastUnstableV1},
};

use super::Mode;
use crate::{portal::PortalCapture, wire::Format};

pub fn is_wayland() -> bool {
    match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => true,
        Ok("x11") => false,
        _ => std::env::var_os("WAYLAND_DISPLAY").is_some(),
    }
}

pub fn supports_extension() -> bool {
    is_wayland() || std::env::var_os("NOSCREEN_X11_OUTPUT").is_some_and(|name| !name.is_empty())
}

pub fn plasma_available() -> bool {
    Connection::connect_to_env()
        .ok()
        .and_then(|connection| registry_queue_init::<StreamState>(&connection).ok())
        .is_some_and(|(globals, _)| {
            globals.contents().with_list(|list| {
                list.iter()
                    .any(|global| global.interface == "zkde_screencast_unstable_v1")
            })
        })
}

#[derive(Default)]
struct StreamState {
    node: Option<u32>,
    failure: Option<String>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for StreamState {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(StreamState: ignore ZkdeScreencastUnstableV1);
delegate_noop!(StreamState: ignore wl_output::WlOutput);

impl Dispatch<ZkdeScreencastStreamUnstableV1, ()> for StreamState {
    fn event(
        state: &mut Self,
        _: &ZkdeScreencastStreamUnstableV1,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            Event::Created { node } => state.node = Some(node),
            Event::Failed { error } => state.failure = Some(error),
            Event::Closed => state.failure = Some("Plasma closed the display.".into()),
            _ => {}
        }
    }
}

struct PlasmaCapture {
    queue: EventQueue<StreamState>,
    state: StreamState,
    stream: ZkdeScreencastStreamUnstableV1,
}

impl PlasmaCapture {
    fn start(mode: Mode, format: Format, stop: &AtomicBool) -> Result<Self> {
        let connection = Connection::connect_to_env().context("Connect to the Wayland session")?;
        let (globals, queue) = registry_queue_init(&connection)?;
        let handle = queue.handle();
        let cast: ZkdeScreencastUnstableV1 = globals
            .bind(&handle, 1..=4, ())
            .context("KWin's screen-sharing protocol is unavailable")?;
        let stream = if mode == Mode::Extend {
            let (width, height) = (i32::from(format.width), i32::from(format.height));
            match wayland_client::Proxy::version(&cast) {
                4.. => cast.stream_virtual_output_with_description(
                    "NoScreen".into(),
                    "NoScreen wireless or USB display".into(),
                    width,
                    height,
                    1.0,
                    Pointer::Embedded.into(),
                    &handle,
                    (),
                ),
                2.. => cast.stream_virtual_output(
                    "NoScreen".into(),
                    width,
                    height,
                    1.0,
                    Pointer::Embedded.into(),
                    &handle,
                    (),
                ),
                _ => bail!("This KWin version does not support virtual displays."),
            }
        } else {
            // wl_output is a multi-instance global and must be bound by its registry ID.
            let outputs = globals.contents().clone_list();
            let output = outputs
                .iter()
                .find(|global| global.interface == "wl_output")
                .context("No monitor found in the Wayland session")?;
            let output = globals.registry().bind::<wl_output::WlOutput, _, _>(
                output.name,
                output.version.min(4),
                &handle,
                (),
            );
            cast.stream_output(&output, Pointer::Embedded.into(), &handle, ())
        };
        let mut capture = Self {
            queue,
            state: StreamState::default(),
            stream,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while capture.state.node.is_none() && !stop.load(Ordering::Relaxed) {
            ensure!(
                Instant::now() < deadline,
                "Plasma did not publish the PipeWire stream."
            );
            capture.poll(50)?;
        }
        ensure!(capture.state.node.is_some(), "Display setup cancelled.");
        Ok(capture)
    }

    fn poll(&mut self, milliseconds: i32) -> Result<()> {
        self.queue.flush()?;
        self.queue.dispatch_pending(&mut self.state)?;
        if let Some(guard) = self.queue.prepare_read() {
            let mut fd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // fd remains borrowed from the wayland read guard for the duration of poll.
            let ready = unsafe { libc::poll(&mut fd, 1, milliseconds) };
            if ready > 0 {
                guard.read()?;
                self.queue.dispatch_pending(&mut self.state)?;
            } else if ready < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error.into());
                }
            }
        }
        if let Some(message) = &self.state.failure {
            bail!("{message}");
        }
        Ok(())
    }
}

impl Drop for PlasmaCapture {
    fn drop(&mut self) {
        self.stream.close();
        let _ = self.queue.flush();
    }
}

fn x11_source(mode: Mode) -> Result<String> {
    let mut source = "ximagesrc show-pointer=true".to_owned();
    if mode == Mode::Extend {
        let name = std::env::var("NOSCREEN_X11_OUTPUT")
            .context("Set NOSCREEN_X11_OUTPUT to an active RandR extension output")?;
        let output = Command::new("xrandr")
            .arg("--listactivemonitors")
            .output()
            .context("Query active X11 outputs with xrandr")?;
        ensure!(
            output.status.success(),
            "xrandr could not query the X11 display."
        );
        let monitors = String::from_utf8(output.stdout)?;
        let geometry = monitors
            .lines()
            .find_map(|line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                (fields.len() >= 4 && fields[3..].contains(&name.as_str())).then(|| fields[2])
            })
            .with_context(|| format!("X11 output {name} is not active"))?;
        let (width_mm, rest) = geometry.split_once('x').context("Invalid monitor size")?;
        let (height_mm, offset) = rest.split_once('+').context("Invalid monitor origin")?;
        let (x, y) = offset.split_once('+').context("Invalid monitor origin")?;
        let width: u32 = width_mm.split('/').next().unwrap_or("").parse()?;
        let height: u32 = height_mm.split('/').next().unwrap_or("").parse()?;
        let x: u32 = x.parse()?;
        let y: u32 = y.parse()?;
        ensure!(width > 0 && height > 0, "Invalid X11 monitor dimensions.");
        let end_x = x
            .checked_add(width - 1)
            .context("Invalid X11 monitor width")?;
        let end_y = y
            .checked_add(height - 1)
            .context("Invalid X11 monitor height")?;
        source.push_str(&format!(" startx={x} starty={y} endx={end_x} endy={end_y}"));
    }
    Ok(source)
}

pub(super) struct Source {
    pub(super) pipeline: String,
    state: SourceState,
}

enum SourceState {
    Plasma(PlasmaCapture),
    Portal { _capture: PortalCapture },
    Remote { _fd: OwnedFd },
    X11,
}

impl Source {
    pub(super) fn open(mode: Mode, format: Format, stop: &AtomicBool) -> Result<Self> {
        if is_wayland() {
            if plasma_available() {
                let cast = PlasmaCapture::start(mode, format.oriented(false), stop)?;
                let node = cast.state.node.context("Missing PipeWire node")?;
                if mode == Mode::Extend && format.height > format.width {
                    rotate_plasma(true)?;
                }
                Ok(Self {
                    pipeline: format!("pipewiresrc path={node} keepalive-time=250"),
                    state: SourceState::Plasma(cast),
                })
            } else {
                let cast = PortalCapture::start(mode, stop)?;
                Ok(Self {
                    pipeline: cast.source(),
                    state: SourceState::Portal { _capture: cast },
                })
            }
        } else {
            Ok(Self {
                pipeline: x11_source(mode)?,
                state: SourceState::X11,
            })
        }
    }

    pub(super) fn from_remote(fd: OwnedFd, node: u32) -> Self {
        Self {
            pipeline: format!(
                "pipewiresrc fd={} path={node} keepalive-time=250",
                fd.as_raw_fd()
            ),
            state: SourceState::Remote { _fd: fd },
        }
    }

    pub(super) fn poll(&mut self) -> Result<()> {
        if let SourceState::Plasma(cast) = &mut self.state {
            cast.poll(0)?;
        }
        Ok(())
    }

    pub(super) fn rotate(&self, portrait: bool) -> Result<()> {
        ensure!(
            matches!(self.state, SourceState::Plasma(_)),
            "Only a Plasma extension can rotate the host desktop"
        );
        rotate_plasma(portrait)
    }
}

pub fn can_rotate_plasma() -> bool {
    is_wayland()
        && plasma_available()
        && std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|directory| directory.join("kscreen-doctor").is_file())
        })
}

fn rotate_plasma(portrait: bool) -> Result<()> {
    let rotation = if portrait { "left" } else { "none" };
    let status = Command::new("kscreen-doctor")
        .arg(format!("output.Virtual-NoScreen.rotation.{rotation}"))
        .output()
        .context("Run kscreen-doctor to rotate the virtual display")?;
    ensure!(
        status.status.success(),
        "Plasma could not rotate the virtual display"
    );
    Ok(())
}
