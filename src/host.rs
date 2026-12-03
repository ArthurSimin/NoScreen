use std::{
    io::{self, ErrorKind, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
use rustls::{ServerConnection, StreamOwned};
use subtle::ConstantTimeEq;

use crate::{
    capture::{self, Capture, Mode, Profile},
    discovery::Advertisement,
    identity::{Identity, random_token},
    input::{Event as InputEvent, Input},
    wire::{
        ALLOW_INPUT, CONTROL, Format, MAGIC, Pairing, ROTATABLE, VIDEO, write_format_change,
        write_frame,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transport {
    Wifi,
    Usb,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub fps: u32,
    pub kbps: u32,
}

#[derive(Debug)]
pub enum Event {
    Ready(Pairing),
    Connecting,
    Streaming(Format, &'static str),
    Stats(Stats),
    Note(String),
    Ended(Option<String>),
}

#[derive(Default)]
struct SessionState {
    stop: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

#[derive(Clone, Copy)]
struct Options {
    transport: Transport,
    mode: Mode,
    profile: Profile,
    control: bool,
}

pub struct Session {
    state: Arc<SessionState>,
    pub events: Receiver<Event>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Session {
    pub fn start(transport: Transport, mode: Mode, profile: Profile, control: bool) -> Self {
        let options = Options {
            transport,
            mode,
            profile,
            control,
        };
        let state = Arc::new(SessionState::default());
        let (send, events) = mpsc::channel();
        let worker = Arc::clone(&state);
        let worker = thread::spawn(move || {
            let result = serve(options, &worker, &send);
            let error = if worker.stop.load(Ordering::Acquire) {
                None
            } else {
                result.err().map(|error| format!("{error:#}"))
            };
            worker.socket.lock().unwrap().take();
            let _ = send.send(Event::Ended(error));
        });
        Self {
            state,
            events,
            worker: Some(worker),
        }
    }

    pub fn stop(&self) {
        let socket = self.state.socket.lock().unwrap();
        self.state.stop.store(true, Ordering::Release);
        if let Some(socket) = socket.as_ref() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

type Tls = StreamOwned<ServerConnection, TcpStream>;

fn secure(tcp: TcpStream, identity: &Identity) -> Result<Tls> {
    tcp.set_nonblocking(false)?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(3)))?;
    tcp.set_write_timeout(Some(Duration::from_millis(900)))?;
    Ok(StreamOwned::new(
        ServerConnection::new(Arc::clone(&identity.config))?,
        tcp,
    ))
}

fn authenticate(stream: &mut Tls, identity: &Identity, kind: u8) -> Result<()> {
    let mut hello = [0; 21];
    stream.read_exact(&mut hello)?;
    ensure!(
        &hello[..4] == MAGIC && hello[4] == kind && bool::from(hello[5..].ct_eq(&identity.token)),
        "Invalid NoScreen pairing"
    );
    Ok(())
}

fn next_socket(listener: &TcpListener, stop: &AtomicBool) -> io::Result<Option<TcpStream>> {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((socket, _)) => return Ok(Some(socket)),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

fn serve(options: Options, state: &SessionState, events: &Sender<Event>) -> Result<()> {
    let address = match options.transport {
        Transport::Usb => Ipv4Addr::LOCALHOST.into(),
        Transport::Wifi => wifi_address()?,
    };
    let listener = TcpListener::bind((address, 0)).context("Open the NoScreen session port")?;
    listener.set_nonblocking(true)?;
    let wifi = options.transport == Transport::Wifi;
    let identity = Identity::load(wifi)?;
    let pairing = Pairing::new(listener.local_addr()?, identity.token, identity.fingerprint);
    let _bridge = if wifi {
        None
    } else {
        Some(UsbBridge::connect(pairing, &state.stop)?)
    };
    let _advertisement = if wifi {
        match Advertisement::start(pairing) {
            Ok(service) => Some(service),
            Err(error) => {
                events.send(Event::Note(format!(
                    "LAN discovery is unavailable: {error}"
                )))?;
                None
            }
        }
    } else {
        None
    };

    let host = Host {
        options,
        state,
        events,
        identity: &identity,
        listener: &listener,
    };
    events.send(Event::Ready(pairing))?;

    while let Some(socket) = next_socket(&listener, &state.stop)? {
        let mut current = state.socket.lock().unwrap();
        if state.stop.load(Ordering::Acquire) {
            break;
        }
        *current = Some(socket.try_clone()?);
        drop(current);

        let mut stream = secure(socket, &identity)?;
        let mut offer = [0; 6];
        let negotiated = authenticate(&mut stream, &identity, VIDEO)
            .and_then(|_| Ok(stream.read_exact(&mut offer)?))
            .and_then(|_| {
                ensure!(offer[5] <= 1, "Invalid orientation");
                Format::fit_panel(
                    u16::from_be_bytes([offer[0], offer[1]]),
                    u16::from_be_bytes([offer[2], offer[3]]),
                    offer[4],
                )
            });
        if let Ok(panel) = negotiated {
            socket2::SockRef::from(&stream.sock).set_send_buffer_size(64 * 1024)?;
            events.send(Event::Connecting)?;
            let result = host.stream(stream, panel, offer[5] == 1);
            if let Err(error) = result.or_else(ignore_disconnect)
                && !state.stop.load(Ordering::Acquire)
            {
                events.send(Event::Note(format!("{error:#}")))?;
            }
            if !state.stop.load(Ordering::Acquire) {
                events.send(Event::Ready(pairing))?;
            }
        }
        state.socket.lock().unwrap().take();
    }
    Ok(())
}

fn ignore_disconnect(error: anyhow::Error) -> Result<()> {
    if error.chain().any(|cause| {
        cause.downcast_ref::<io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::UnexpectedEof
            )
        })
    }) {
        Ok(())
    } else {
        Err(error)
    }
}

struct Host<'a> {
    options: Options,
    state: &'a SessionState,
    events: &'a Sender<Event>,
    identity: &'a Identity,
    listener: &'a TcpListener,
}

struct Remote {
    stop: AtomicBool,
    orientation: AtomicBool,
    format: Mutex<Format>,
    changing: AtomicBool,
    nonce: [u8; 16],
    rotatable: bool,
}

impl Host<'_> {
    fn stream(&self, mut stream: Tls, panel: Format, phone_portrait: bool) -> Result<()> {
        let mode = self.options.mode;
        let rotatable = mode == Mode::Extend && capture::can_rotate_plasma();
        let portrait = rotatable && phone_portrait;
        let mut profile = self.options.profile.negotiate(panel);
        profile.format = profile.format.oriented(portrait);
        let (capture, input) = self.start_media(profile)?;
        let remote = Remote {
            stop: AtomicBool::new(false),
            orientation: AtomicBool::new(portrait),
            format: Mutex::new(profile.format),
            changing: AtomicBool::new(false),
            nonce: random_token()?,
            rotatable,
        };
        let mut welcome = [0; 26];
        welcome[..9].copy_from_slice(&profile.format.header());
        welcome[9] = (u8::from(input.is_some()) * ALLOW_INPUT) | (u8::from(rotatable) * ROTATABLE);
        welcome[10..].copy_from_slice(&remote.nonce);
        stream
            .write_all(&welcome)
            .context("Send the display format")?;
        stream.flush()?;
        thread::scope(|scope| {
            let control = scope.spawn(|| self.control(&remote, input));
            let result = self.video(&mut stream, capture, profile, &remote);
            remote.stop.store(true, Ordering::Release);
            let _ = control.join();
            result
        })
    }

    fn start_media(&self, profile: Profile) -> Result<(Capture, Option<Input>)> {
        let mode = self.options.mode;
        let stop = &self.state.stop;
        #[cfg(target_os = "linux")]
        if self.options.control
            && mode != Mode::Test
            && capture::is_wayland()
            && !capture::plasma_available()
        {
            let (input, fd, node) = Input::start_portal(mode, stop)?;
            return Ok((Capture::start_remote(fd, node, profile, stop)?, Some(input)));
        }

        let capture = Capture::start(mode, profile, stop)?;
        let input = if self.options.control && mode != Mode::Test {
            match Input::new(mode) {
                Ok(input) => Some(input),
                Err(error) => {
                    self.events.send(Event::Note(format!(
                        "Remote control is unavailable: {error:#}"
                    )))?;
                    None
                }
            }
        } else {
            None
        };
        Ok((capture, input))
    }

    fn video(
        &self,
        stream: &mut Tls,
        mut capture: Capture,
        mut profile: Profile,
        remote: &Remote,
    ) -> Result<()> {
        let mut clock = StreamClock::new();
        while !self.state.stop.load(Ordering::Acquire) {
            let orientation = remote.orientation.load(Ordering::Acquire);
            if remote.rotatable
                && (profile.format.height > profile.format.width) != orientation
                && profile.format.width != profile.format.height
            {
                let format = profile.format.oriented(orientation);
                remote.changing.store(true, Ordering::Release);
                profile.format = format;
                capture.reorient(profile, &self.state.stop)?;
                write_format_change(&mut *stream, format)?;
                stream.flush()?;
                *remote.format.lock().unwrap() = format;
                remote.changing.store(false, Ordering::Release);
                clock = StreamClock::new();
            }

            if let Some(sample) = capture.next_frame()? {
                let buffer = sample
                    .buffer()
                    .context("The encoder returned an empty buffer")?;
                let frame = buffer.map_readable()?;
                let pts = buffer
                    .pts()
                    .map(gst::ClockTime::useconds)
                    .unwrap_or_else(|| clock.start.elapsed().as_micros() as u64);
                let relative_pts = pts.saturating_sub(*clock.first_pts.get_or_insert(pts));
                write_frame(&mut *stream, relative_pts, frame.as_slice())
                    .context("Receiver disconnected or fell behind")?;
                stream.flush()?;
                clock.frames += 1;
                clock.bytes += frame.len();
                clock.last_message = Instant::now();
                if !clock.announced {
                    clock.announced = true;
                    self.events
                        .send(Event::Streaming(profile.format, capture.encoder))?;
                }
            } else if clock.last_message.elapsed() >= Duration::from_secs(1) {
                write_frame(&mut *stream, 0, &[]).context("Receiver disconnected")?;
                stream.flush()?;
                clock.last_message = Instant::now();
            }
            clock.report(self.events)?;
        }
        stream.conn.send_close_notify();
        let _ = stream.flush();
        Ok(())
    }

    fn control(&self, remote: &Remote, mut input: Option<Input>) -> Result<()> {
        if input.is_none() && !remote.rotatable {
            return Ok(());
        }
        let mut format = *remote.format.lock().unwrap();
        while let Some(socket) = next_socket(self.listener, &remote.stop)? {
            let mut stream = secure(socket, self.identity)?;
            let mut nonce = [0; 16];
            if authenticate(&mut stream, self.identity, CONTROL).is_err()
                || stream.read_exact(&mut nonce).is_err()
                || !bool::from(nonce.ct_eq(&remote.nonce))
            {
                continue;
            }
            stream
                .sock
                .set_read_timeout(Some(Duration::from_millis(150)))?;
            let result = self.control_events(remote, &mut input, &mut format, &mut stream);
            if let Some(input) = input.as_mut() {
                let _ = input.apply(InputEvent::Reset);
            }
            if let Err(error) = result {
                eprintln!("NoScreen control: {error:#}");
            }
        }
        Ok(())
    }

    fn control_events(
        &self,
        remote: &Remote,
        input: &mut Option<Input>,
        format: &mut Format,
        stream: &mut Tls,
    ) -> Result<()> {
        let mut message = [0; 10];
        let mut offset = 0;
        while !remote.stop.load(Ordering::Acquire) && !self.state.stop.load(Ordering::Acquire) {
            match stream.read(&mut message[offset..]) {
                Ok(0) => break,
                Ok(read) => offset += read,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(error) => return ignore_disconnect(error.into()),
            }
            if offset != message.len() {
                continue;
            }
            offset = 0;
            if message[0] == 6 && message[1] <= 1 && remote.rotatable {
                if let Some(input) = input.as_mut() {
                    input.apply(InputEvent::Reset)?;
                }
                remote.orientation.store(message[1] == 1, Ordering::Release);
                continue;
            }
            if remote.changing.load(Ordering::Acquire) {
                continue;
            }
            let target = *remote.format.lock().unwrap();
            if *format != target && input.is_some() {
                *input = Some(Input::new(self.options.mode)?);
                *format = target;
            }
            if let Some(input) = input.as_mut() {
                let geometry = if message[0] == 1 {
                    input.size()?
                } else {
                    (1, 1)
                };
                if let Some(event) = parse_input(message, target, geometry) {
                    input.apply(event)?;
                }
            }
        }
        Ok(())
    }
}

struct StreamClock {
    start: Instant,
    interval: Instant,
    last_message: Instant,
    first_pts: Option<u64>,
    frames: u32,
    bytes: usize,
    announced: bool,
}

impl StreamClock {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            start: now,
            interval: now,
            last_message: now,
            first_pts: None,
            frames: 0,
            bytes: 0,
            announced: false,
        }
    }

    fn report(&mut self, events: &Sender<Event>) -> Result<()> {
        let seconds = self.interval.elapsed().as_secs_f64();
        if self.announced && seconds >= 1.0 {
            events.send(Event::Stats(Stats {
                fps: (f64::from(self.frames) / seconds).round() as u32,
                kbps: (self.bytes as f64 * 0.008 / seconds).round() as u32,
            }))?;
            self.interval = Instant::now();
            self.frames = 0;
            self.bytes = 0;
        }
        Ok(())
    }
}

fn parse_input(message: [u8; 10], format: Format, desktop: (u32, u32)) -> Option<InputEvent> {
    let a = i32::from_be_bytes(message[2..6].try_into().ok()?);
    let b = i32::from_be_bytes(message[6..].try_into().ok()?);
    let pressed = message[1] == 1;
    let units = |number: i32| f64::from(number.clamp(-1_048_576, 1_048_576)) / 256.0;
    match message[0] {
        1 => {
            let scale_x = f64::from(format.width) / f64::from(desktop.0.max(1));
            let scale_y = f64::from(format.height) / f64::from(desktop.1.max(1));
            let scale = scale_x.min(scale_y);
            let coordinate = |value: i32, axis: f64| {
                let normalized = f64::from(u16::try_from(value).ok()?) / f64::from(u16::MAX);
                Some(
                    (((normalized - 0.5) * axis / scale + 0.5).clamp(0.0, 1.0)
                        * f64::from(u16::MAX))
                    .round() as u16,
                )
            };
            Some(InputEvent::Absolute {
                x: coordinate(a, scale_x)?,
                y: coordinate(b, scale_y)?,
            })
        }
        2 => Some(InputEvent::Relative {
            x: units(a),
            y: units(b),
        }),
        3 if (272..=276).contains(&a) && message[1] <= 1 => Some(InputEvent::Button {
            code: a as u16,
            pressed,
        }),
        4 => Some(InputEvent::Scroll {
            x: units(a),
            y: units(b),
        }),
        5 if (1..=255).contains(&a) && message[1] <= 1 => Some(InputEvent::Key {
            code: a as u16,
            pressed,
        }),
        7 => Some(InputEvent::Reset),
        _ => None,
    }
}
fn wifi_address() -> Result<IpAddr> {
    if let Ok(address) = std::env::var("NOSCREEN_BIND_IP") {
        let address: IpAddr = address
            .parse()
            .context("Invalid NOSCREEN_BIND_IP address")?;
        ensure!(
            !address.is_unspecified() && !address.is_loopback() && !address.is_multicast(),
            "NOSCREEN_BIND_IP must be a reachable address on this computer."
        );
        return Ok(address);
    }
    // UDP connect performs a route lookup without sending packets.
    let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    route
        .connect((Ipv4Addr::new(192, 0, 2, 1), 9))
        .context("Connect the computer to your local network first")?;
    Ok(route.local_addr()?.ip())
}

struct UsbBridge {
    port: String,
}

impl UsbBridge {
    fn connect(pairing: Pairing, stop: &AtomicBool) -> Result<Self> {
        let port = format!("tcp:{}", pairing.address.port());
        adb(&["reverse", "--no-rebind", &port, &port])
            .context("Connect an Android device with USB debugging authorized")?;
        let bridge = Self { port };
        if !stop.load(Ordering::Relaxed) {
            adb(&[
                "shell",
                "am",
                "start",
                "-n",
                "io.noscreen.receiver/.MainActivity",
                "--es",
                "pairing",
                &pairing.to_string(),
            ])
            .context("Open the NoScreen Android receiver over USB")?;
        }
        Ok(bridge)
    }
}

impl Drop for UsbBridge {
    fn drop(&mut self) {
        let _ = adb(&["reverse", "--remove", &self.port]);
    }
}

fn adb(arguments: &[&str]) -> Result<()> {
    let result = Command::new("adb")
        .arg("-d")
        .args(arguments)
        .output()
        .context("Android Debug Bridge (adb) is required for USB")?;
    let stdout = String::from_utf8_lossy(&result.stdout);
    if result.status.success() && !stdout.contains("Error:") && !stdout.contains("Error type") {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&result.stderr);
    // The adb shell can echo the pairing intent on failure. Keep credentials out of diagnostics.
    let error = stderr
        .lines()
        .chain(stdout.lines())
        .filter(|line| !line.contains("Intent") && !line.contains("noscreen://"))
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    Err(anyhow!("adb: {error}"))
}
