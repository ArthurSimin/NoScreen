use std::collections::BTreeSet;

use crate::capture::Mode;
use anyhow::{Result, ensure};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
use crate::windows::WindowsInput as PlatformInput;
#[cfg(target_os = "linux")]
use linux::Backend as PlatformInput;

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
    backend: PlatformInput,
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u16>,
}

impl Input {
    pub fn new(mode: Mode) -> Result<Self> {
        ensure!(
            mode != Mode::Test,
            "Remote controls require a desktop source."
        );
        Ok(Self::with_backend(PlatformInput::new(mode)?))
    }

    #[cfg(target_os = "linux")]
    pub fn start_portal(
        mode: Mode,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<(Self, std::os::fd::OwnedFd, u32)> {
        let (backend, fd, node) = PlatformInput::start_portal(mode, stop)?;
        Ok((Self::with_backend(backend), fd, node))
    }

    pub fn size(&mut self) -> Result<(u32, u32)> {
        self.backend.size()
    }

    fn with_backend(backend: PlatformInput) -> Self {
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
