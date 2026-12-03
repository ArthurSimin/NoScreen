use std::{
    io::{self, Read},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::RecvTimeoutError,
    },
    time::Duration,
};

use anyhow::{Result, bail};
use noscreen::{
    capture::{Mode, NATIVE, PROFILES},
    host::{Event, Session, Transport},
    viewer::{self, Viewer},
    wire::Pairing,
};

#[cfg(feature = "desktop")]
mod ui;

fn main() -> Result<()> {
    #[cfg(windows)]
    noscreen::windows::initialize_dpi();
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("view") => view(&args[1..]),
        Some("--help" | "-h") => {
            println!(
                "NoScreen\nRun without arguments to open the desktop app.\n\
                noscreen serve <wifi|usb> <extend|mirror|test> [native|720p|1080p|1080p60] [--control]\n\
                noscreen view <PAIRING_LINK|->"
            );
            Ok(())
        }
        Some(_) => bail!("Unknown command. Run noscreen --help."),
        None => desktop(),
    }
}

#[cfg(feature = "desktop")]
fn desktop() -> Result<()> {
    ui::open();
    Ok(())
}

#[cfg(not(feature = "desktop"))]
fn desktop() -> Result<()> {
    bail!("The desktop interface is disabled. Run noscreen --help.")
}

fn interrupt() -> Result<Arc<AtomicBool>> {
    let stopping = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stopping);
    ctrlc::set_handler(move || flag.store(true, Ordering::Release))?;
    Ok(stopping)
}

fn serve(args: &[String]) -> Result<()> {
    let (control, args) = match args.split_last() {
        Some((last, rest)) if last == "--control" => (true, rest),
        _ => (false, args),
    };
    let transport = match args.first().map(String::as_str) {
        Some("wifi") => Transport::Wifi,
        Some("usb") => Transport::Usb,
        _ => bail!("Choose a connection: wifi or usb."),
    };
    let mode = match args.get(1).map(String::as_str) {
        Some("extend") => Mode::Extend,
        Some("mirror") => Mode::Mirror,
        Some("test") => Mode::Test,
        _ => bail!("Choose a display mode: extend, mirror or test."),
    };
    let profile = match args.get(2).map(String::as_str) {
        None | Some("native") => NATIVE,
        Some("720p") => PROFILES[0],
        Some("1080p") => PROFILES[1],
        Some("1080p60") => PROFILES[2],
        _ => bail!("Choose a profile: native, 720p, 1080p or 1080p60."),
    };
    if args.len() > 3 {
        bail!("Too many arguments. Run noscreen --help.");
    }
    let stopping = interrupt()?;
    let session = Session::start(transport, mode, profile, control);
    while !stopping.load(Ordering::Acquire) {
        let event = match session.events.recv_timeout(Duration::from_millis(150)) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match event {
            Event::Ready(pairing) if transport == Transport::Wifi => println!("{pairing}"),
            Event::Ready(_) => eprintln!("Waiting for the USB receiver…"),
            Event::Connecting => eprintln!("Receiver paired. Starting capture…"),
            Event::Streaming(format, encoder) => eprintln!(
                "Streaming {}×{} at {} fps · {encoder}",
                format.width, format.height, format.fps
            ),
            Event::Stats(stats) => eprintln!("{} fps · {} kbps", stats.fps, stats.kbps),
            Event::Note(message) => eprintln!("{message}"),
            Event::Ended(Some(error)) => bail!("{error}"),
            Event::Ended(None) => return Ok(()),
        }
    }
    Ok(())
}

fn view(args: &[String]) -> Result<()> {
    let [arg] = args else {
        bail!("Provide the pairing link or use - to read it from standard input.")
    };
    let mut link = String::new();
    let pairing: Pairing = if arg == "-" {
        io::stdin().take(1024).read_to_string(&mut link)?;
        link.trim().parse()?
    } else {
        arg.parse()?
    };
    let stopping = interrupt()?;
    let viewer = Viewer::start(pairing);
    while !stopping.load(Ordering::Acquire) {
        match viewer.events.recv_timeout(Duration::from_millis(150)) {
            Ok(viewer::Event::Connected(format)) => eprintln!(
                "Connected {}×{} at {} fps",
                format.width, format.height, format.fps
            ),
            Ok(viewer::Event::Ended(Some(error))) => bail!("{error}"),
            Ok(viewer::Event::Ended(None)) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    Ok(())
}
