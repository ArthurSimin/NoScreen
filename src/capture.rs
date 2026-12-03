use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use gst::prelude::*;

use crate::wire::Format;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
pub use crate::windows::supports_extension;
#[cfg(target_os = "linux")]
pub use linux::{can_rotate_plasma, is_wayland, plasma_available, supports_extension};

#[cfg(windows)]
pub fn can_rotate_plasma() -> bool {
    false
}

pub fn platform_name() -> &'static str {
    #[cfg(windows)]
    {
        "Windows"
    }
    #[cfg(target_os = "linux")]
    {
        if is_wayland() { "Wayland" } else { "X11" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Extend,
    Mirror,
    Test,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub label: &'static str,
    pub format: Format,
    bitrate: u16,
}

pub const NATIVE: Profile = Profile {
    label: "Match receiver",
    format: Format {
        width: 0,
        height: 0,
        fps: 60,
    },
    bitrate: 6500,
};

pub const PROFILES: [Profile; 3] = [
    Profile {
        label: "720p · 30 fps",
        format: Format {
            width: 1280,
            height: 720,
            fps: 30,
        },
        bitrate: 3500,
    },
    Profile {
        label: "1080p · 30 fps",
        format: Format {
            width: 1920,
            height: 1080,
            fps: 30,
        },
        bitrate: 6500,
    },
    Profile {
        label: "1080p · 60 fps",
        format: Format {
            width: 1920,
            height: 1080,
            fps: 60,
        },
        bitrate: 9500,
    },
];

impl Profile {
    pub fn negotiate(self, panel: Format) -> Self {
        if self.format.width == 0 {
            Self {
                format: panel,
                ..self
            }
        } else {
            Self {
                format: Format {
                    fps: self.format.fps.min(panel.fps),
                    ..self.format
                },
                ..self
            }
        }
    }
}

pub struct Capture {
    pipeline: gst::Pipeline,
    sink: gst_app::AppSink,
    bus: gst::Bus,
    #[cfg(target_os = "linux")]
    source: Option<linux::Source>,
    first: Option<gst::Sample>,
    pub encoder: &'static str,
}

impl Capture {
    pub fn start(mode: Mode, profile: Profile, stop: &AtomicBool) -> Result<Self> {
        gst::init().context("Initialize GStreamer")?;
        if mode == Mode::Test {
            return Self::start_pipeline("videotestsrc is-live=true pattern=ball", profile, stop);
        }
        #[cfg(target_os = "linux")]
        {
            Self::from_linux_source(
                linux::Source::open(mode, profile.format, stop)?,
                profile,
                stop,
            )
        }
        #[cfg(windows)]
        {
            let mut failure = anyhow!("No Windows display capture source is available");
            for source in crate::windows::capture_sources(mode)? {
                if stop.load(Ordering::Relaxed) {
                    bail!("Display setup cancelled.");
                }
                match Self::start_pipeline(&source, profile, stop) {
                    Ok(capture) => return Ok(capture),
                    Err(error) => failure = error,
                }
            }
            Err(failure).context("Windows desktop capture failed")
        }
    }

    #[cfg(target_os = "linux")]
    pub fn start_remote(
        fd: std::os::fd::OwnedFd,
        node: u32,
        profile: Profile,
        stop: &AtomicBool,
    ) -> Result<Self> {
        gst::init().context("Initialize GStreamer")?;
        Self::from_linux_source(linux::Source::from_remote(fd, node), profile, stop)
    }

    #[cfg(target_os = "linux")]
    fn from_linux_source(
        source: linux::Source,
        profile: Profile,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let mut capture = Self::start_pipeline(&source.pipeline, profile, stop)?;
        capture.source = Some(source);
        Ok(capture)
    }

    #[cfg(target_os = "linux")]
    pub fn reorient(&mut self, profile: Profile, stop: &AtomicBool) -> Result<()> {
        let source = self
            .source
            .as_ref()
            .context("No reorientable display source")?;
        // Keeping the source alive retains the existing output and its windows.
        self.pipeline
            .set_state(gst::State::Null)
            .context("Pause the previous encoder")?;
        source.rotate(profile.format.height > profile.format.width)?;
        let mut replacement = Self::start_pipeline(&source.pipeline, profile, stop)?;
        replacement.source = self.source.take();
        *self = replacement;
        Ok(())
    }

    #[cfg(windows)]
    pub fn reorient(&mut self, _: Profile, _: &AtomicBool) -> Result<()> {
        bail!("Arrange and rotate Windows displays from Windows Display Settings")
    }

    fn start_pipeline(source: &str, profile: Profile, stop: &AtomicBool) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let hardware_factory = "vah264enc";
        #[cfg(windows)]
        let hardware_factory = "mfh264enc";
        if std::env::var_os("NOSCREEN_SOFTWARE_ENCODING").is_none()
            && gst::ElementFactory::find(hardware_factory).is_some()
        {
            match Self::build(source, profile, true)
                .and_then(|capture| capture.with_first_frame(stop))
            {
                Ok(capture) => return Ok(capture),
                Err(error) => eprintln!("NoScreen: {error:#}. Trying software H.264."),
            }
        }
        ensure!(!stop.load(Ordering::Relaxed), "Display setup cancelled.");
        let capture = Self::build(source, profile, false)?;
        #[cfg(windows)]
        {
            // DXGI can reject an indirect-output session asynchronously. Check the
            // first frame so the caller can retry the output via Graphics Capture.
            capture.with_first_frame(stop)
        }
        #[cfg(target_os = "linux")]
        {
            Ok(capture)
        }
    }

    fn with_first_frame(mut self, stop: &AtomicBool) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
            if let Some(frame) = self.next_frame()? {
                self.first = Some(frame);
                return Ok(self);
            }
        }
        bail!("The capture pipeline did not produce a video frame")
    }

    fn build(source: &str, profile: Profile, hardware: bool) -> Result<Self> {
        let Format { width, height, fps } = profile.format;
        let bitrate = profile.bitrate;
        let pixel = if hardware { "NV12" } else { "I420" };
        let (encoder, name) = if hardware {
            #[cfg(target_os = "linux")]
            let settings = (
                format!(
                    "vah264enc rate-control=cbr target-usage=7 bitrate={bitrate} key-int-max={fps} b-frames=0 ref-frames=1"
                ),
                "VA-API H.264",
            );
            #[cfg(windows)]
            let settings = (
                format!(
                    "mfh264enc low-latency=true bitrate={bitrate} gop-size={fps} bframes=0 cabac=false"
                ),
                "Media Foundation H.264",
            );
            settings
        } else {
            (
                format!(
                    "x264enc tune=zerolatency speed-preset=ultrafast bitrate={bitrate} key-int-max={fps} byte-stream=true vbv-buf-capacity=100"
                ),
                "Software H.264",
            )
        };
        let requested = if source.starts_with("pipewiresrc") {
            format!(" ! video/x-raw,framerate=[0/1,{fps}/1]")
        } else {
            String::new()
        };
        let pipeline = gst::parse::launch(&format!(
            "{source}{requested} ! queue max-size-buffers=1 max-size-bytes=0 max-size-time=0 leaky=downstream \
            ! videorate drop-only=true max-rate={fps} ! videoscale add-borders=true ! videoconvert \
            ! video/x-raw,format={pixel},width={width},height={height},framerate={fps}/1,pixel-aspect-ratio=1/1 \
            ! {encoder} ! video/x-h264,profile=constrained-baseline \
            ! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au \
            ! appsink name=video sync=false max-buffers=1 wait-on-eos=false"
        )).context("Create the display capture pipeline. Check the GStreamer capture and H.264 plugins")?
            .downcast::<gst::Pipeline>().map_err(|_| anyhow!("Invalid GStreamer pipeline"))?;
        let sink = pipeline
            .by_name("video")
            .unwrap()
            .downcast::<gst_app::AppSink>()
            .unwrap();
        let bus = pipeline.bus().unwrap();
        let capture = Self {
            pipeline,
            sink,
            bus,
            #[cfg(target_os = "linux")]
            source: None,
            first: None,
            encoder: name,
        };
        capture
            .pipeline
            .set_state(gst::State::Playing)
            .context("Start screen capture")?;
        Ok(capture)
    }

    pub fn next_frame(&mut self) -> Result<Option<gst::Sample>> {
        #[cfg(target_os = "linux")]
        if let Some(source) = &mut self.source {
            source.poll()?;
        }
        while let Some(message) = self.bus.pop() {
            match message.view() {
                gst::MessageView::Error(error) => bail!("Capture failed: {}", error.error()),
                gst::MessageView::Eos(_) => bail!("The capture source ended."),
                _ => {}
            }
        }
        Ok(self.first.take().or_else(|| {
            self.sink
                .try_pull_sample(gst::ClockTime::from_mseconds(100))
        }))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the GStreamer H.264 runtime plugins"]
    fn gst_h264_pipeline_encodes_a_frame() {
        let stop = AtomicBool::new(false);
        let capture = Capture::start(Mode::Test, PROFILES[0], &stop).unwrap();
        let mut capture = capture.with_first_frame(&stop).unwrap();
        let frame = capture.next_frame().unwrap().unwrap();
        let caps = frame.caps().unwrap().structure(0).unwrap();
        assert_eq!(caps.name(), "video/x-h264");
        assert_eq!(caps.get::<&str>("alignment").unwrap(), "au");
        assert_eq!(caps.get::<&str>("stream-format").unwrap(), "byte-stream");
        assert!(frame.buffer().unwrap().size() > 0);
    }
}
