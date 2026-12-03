#[cfg(target_os = "linux")]
mod x11;

use std::{
    fs,
    io::{ErrorKind, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use gst::prelude::*;
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{WebPkiSupportedAlgorithms, ring, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{
    identity::settings_dir,
    wire::{Format, MAGIC, Pairing, VideoPacket, read_packet},
};

#[derive(Debug)]
pub enum Event {
    Connected(Format),
    Ended(Option<String>),
}

#[derive(Clone, Copy)]
pub struct ViewOptions {
    pub panel: Format,
    pub fullscreen: bool,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            panel: Format {
                width: 1600,
                height: 900,
                fps: 60,
            },
            fullscreen: false,
        }
    }
}

#[derive(Default)]
struct State {
    stop: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

pub struct Viewer {
    state: Arc<State>,
    pub events: Receiver<Event>,
}

impl Viewer {
    pub fn start(pairing: Pairing) -> Self {
        Self::start_with_options(pairing, ViewOptions::default())
    }

    pub fn start_with_options(pairing: Pairing, options: ViewOptions) -> Self {
        let state = Arc::new(State::default());
        let worker = Arc::clone(&state);
        let (send, events) = mpsc::channel();
        thread::spawn(move || {
            let result = view(pairing, options, &worker, &send);
            let error = if worker.stop.load(Ordering::Acquire) {
                None
            } else {
                result.err().map(|error| format!("{error:#}"))
            };
            worker.socket.lock().unwrap().take();
            let _ = send.send(Event::Ended(error));
        });
        Self { state, events }
    }

    pub fn stop(&self) {
        let socket = self.state.socket.lock().unwrap();
        self.state.stop.store(true, Ordering::Release);
        if let Some(socket) = socket.as_ref() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn view(
    pairing: Pairing,
    options: ViewOptions,
    state: &State,
    events: &Sender<Event>,
) -> Result<()> {
    let tcp = TcpStream::connect_timeout(&pairing.address, Duration::from_secs(4))
        .context("Connect to the paired desktop")?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(60)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
    {
        let mut socket = state.socket.lock().unwrap();
        if state.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        *socket = Some(tcp.try_clone()?);
    }
    let algorithms = ring::default_provider().signature_verification_algorithms;
    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pin {
            fingerprint: pairing.fingerprint,
            algorithms,
        }))
        .with_no_client_auth();
    let client = ClientConnection::new(Arc::new(config), ServerName::try_from("noscreen.local")?)?;
    let mut stream = StreamOwned::new(client, tcp);
    let portrait = options.panel.height > options.panel.width;
    stream.write_all(&options.panel.video_request(&pairing.token, portrait))?;
    stream.flush()?;
    let mut header = [0; 26];
    stream
        .read_exact(&mut header)
        .context("The paired desktop did not offer a display")?;
    ensure!(
        &header[..4] == MAGIC,
        "This desktop uses an incompatible NoScreen version"
    );
    let format = Format::from_dimensions(header[4..9].try_into()?)?;
    stream
        .sock
        .set_read_timeout(Some(Duration::from_secs(12)))?;
    gst::init()?;
    let mut playback = Playback::start(options.fullscreen)?;
    events.send(Event::Connected(format))?;
    while !state.stop.load(Ordering::Acquire) {
        #[cfg(target_os = "linux")]
        if let Some(window) = &playback.x11_window
            && window.closed()?
        {
            return Ok(());
        }
        while let Some(message) = playback.bus.pop() {
            match message.view() {
                gst::MessageView::Error(error) => {
                    bail!("Video playback stopped: {}", error.error())
                }
                gst::MessageView::Eos(_) => return Ok(()),
                _ => {}
            }
        }
        match read_packet(&mut stream) {
            Ok(VideoPacket::Heartbeat) => {}
            Ok(VideoPacket::Frame(time, data)) => {
                let mut frame = gst::Buffer::from_mut_slice(data);
                let pts = time.min(u64::MAX / 1000 - 1);
                frame
                    .get_mut()
                    .unwrap()
                    .set_pts(gst::ClockTime::from_useconds(pts));
                playback.source.push_buffer(frame)?;
            }
            Ok(VideoPacket::Format(format)) => {
                drop(playback);
                playback = Playback::start(options.fullscreen)?;
                events.send(Event::Connected(format))?;
            }
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset
                ) =>
            {
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

struct Playback {
    pipeline: gst::Pipeline,
    source: gst_app::AppSrc,
    bus: gst::Bus,
    #[cfg(target_os = "linux")]
    x11_window: Option<x11::FullscreenWindow>,
}

impl Playback {
    fn start(fullscreen: bool) -> Result<Self> {
        #[cfg(windows)]
        let sink = format!("d3d11videosink fullscreen-toggle-mode=6 fullscreen={fullscreen}");
        #[cfg(target_os = "linux")]
        let (sink, x11_window) = if fullscreen && !crate::capture::is_wayland() {
            (
                "videoconvert ! ximagesink name=screen",
                Some(x11::FullscreenWindow::open()?),
            )
        } else if fullscreen && gst::ElementFactory::find("waylandsink").is_some() {
            ("videoconvert ! waylandsink fullscreen=true", None)
        } else {
            ("videoconvert ! autovideosink", None)
        };
        let pipeline = gst::parse::launch(&format!(
            "appsrc name=stream is-live=true format=time ! video/x-h264,stream-format=byte-stream,alignment=au             ! h264parse ! decodebin ! queue max-size-buffers=1 max-size-bytes=0 max-size-time=0 leaky=downstream             ! {sink} sync=false"
        )).context("Create the desktop video receiver. Check the GStreamer H.264 decoder and video output")?
            .downcast::<gst::Pipeline>().map_err(|_| anyhow::anyhow!("Invalid playback pipeline"))?;
        #[cfg(target_os = "linux")]
        if let Some(window) = &x11_window {
            use gst_video::prelude::VideoOverlayExtManual;
            let overlay = pipeline
                .by_name("screen")
                .and_then(|sink| sink.dynamic_cast::<gst_video::VideoOverlay>().ok())
                .context("The X11 video sink does not provide a window overlay")?;
            // The X11 window outlives the pipeline and the live video sink.
            unsafe {
                overlay.set_window_handle(window.handle());
            }
        }
        let source = pipeline
            .by_name("stream")
            .unwrap()
            .downcast::<gst_app::AppSrc>()
            .unwrap();
        let bus = pipeline.bus().unwrap();
        let playback = Self {
            pipeline,
            source,
            bus,
            #[cfg(target_os = "linux")]
            x11_window,
        };
        playback.pipeline.set_state(gst::State::Playing)?;
        Ok(playback)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[derive(Debug)]
struct Pin {
    fingerprint: [u8; 32],
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let fingerprint = Sha256::digest(cert);
        if bool::from(fingerprint.as_slice().ct_eq(&self.fingerprint)) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[derive(Default)]
pub struct Preferences {
    pub preferred: Option<Pairing>,
    pub auto_connect: bool,
    pub fullscreen: bool,
}

impl Preferences {
    pub fn load() -> Self {
        let Ok(directory) = settings_dir() else {
            return Self::default();
        };
        let preferred = fs::read_to_string(directory.join("viewer-pairing"))
            .ok()
            .and_then(|link| link.trim().parse().ok());
        let auto_connect = fs::read_to_string(directory.join("viewer-auto"))
            .is_ok_and(|value| value.trim() == "on");
        let fullscreen = fs::read_to_string(directory.join("viewer-fullscreen"))
            .is_ok_and(|value| value.trim() == "on");
        Self {
            preferred,
            auto_connect,
            fullscreen,
        }
    }

    pub fn save(&self) -> Result<()> {
        let directory = settings_dir()?;
        fs::create_dir_all(&directory)?;
        fs::write(
            directory.join("viewer-auto"),
            if self.auto_connect { "on" } else { "off" },
        )?;
        fs::write(
            directory.join("viewer-fullscreen"),
            if self.fullscreen { "on" } else { "off" },
        )?;
        let path = directory.join("viewer-pairing");
        if let Some(pairing) = self.preferred {
            let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
            writeln!(temp, "{pairing}")?;
            temp.persist(path)?;
        } else if let Err(error) = fs::remove_file(path)
            && error.kind() != ErrorKind::NotFound
        {
            return Err(error.into());
        }
        Ok(())
    }
}
