use std::{io, mem::size_of, ptr, sync::Once};

use anyhow::{Context, Result, bail, ensure};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, GetLastError, LPARAM, RECT, SetLastError},
        Graphics::Gdi::{
            DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW, EnumDisplayDevicesW,
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
                KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE,
                MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
                MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
                MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
                MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput,
                VK_PAUSE,
            },
            WindowsAndMessaging::{
                GetSystemMetrics, MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, XBUTTON1, XBUTTON2,
            },
        },
    },
    core::BOOL,
};

use crate::{capture::Mode, input::Event};

pub fn initialize_dpi() {
    static INITIALIZE: Once = Once::new();
    INITIALIZE.call_once(|| {
        // Set the process default before GPUI creates a window or GDI reads any monitor coordinates.
        unsafe {
            if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0
                && GetLastError() == ERROR_INVALID_PARAMETER
            {
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE);
            }
        }
    });
}

pub fn supports_extension() -> bool {
    select_monitor(Mode::Extend).is_ok()
}

pub fn capture_sources(mode: Mode) -> Result<Vec<String>> {
    let monitor = select_monitor(mode)?;
    let apis = if mode == Mode::Extend {
        ["wgc", "dxgi"]
    } else {
        ["dxgi", "wgc"]
    };
    Ok(apis
        .into_iter()
        .map(|api| {
            // System-memory caps make the source copy its texture for the CPU video pipeline.
            format!(
                "d3d11screencapturesrc monitor-handle={} capture-api={api} show-cursor=true ! video/x-raw",
                monitor.handle
            )
        })
        .collect())
}

struct Monitor {
    handle: usize,
    device: String,
    bounds: RECT,
    primary: bool,
}

fn read_monitor(handle: HMONITOR) -> Result<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // cbSize tells Win32 that the pointer refers to a writable MONITORINFOEXW.
    if unsafe { GetMonitorInfoW(handle, (&raw mut info).cast()) } == 0 {
        return Err(io::Error::last_os_error()).context("Read Windows monitor geometry");
    }
    let bounds = info.monitorInfo.rcMonitor;
    ensure!(
        bounds.left < bounds.right && bounds.top < bounds.bottom,
        "Windows returned an empty monitor."
    );
    Ok(Monitor {
        handle: handle as usize,
        device: device_name(&info.szDevice),
        bounds,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

fn select_monitor(mode: Mode) -> Result<Monitor> {
    ensure!(
        mode != Mode::Test,
        "Test mode does not use a Windows monitor."
    );
    initialize_dpi();

    let mut monitors = Vec::<Monitor>::new();
    // EnumDisplayMonitors calls collect_monitor synchronously while monitors remains writable.
    let result = unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect_monitor),
            (&raw mut monitors) as LPARAM,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error()).context("Enumerate Windows monitors");
    }

    let mirrors = mirror_drivers();
    monitors.retain(|monitor| !mirrors.contains(&monitor.device));
    let primary = monitors
        .iter()
        .find(|monitor| monitor.primary)
        .context("Windows did not report an active primary monitor")?;
    let primary_origin = (primary.bounds.left, primary.bounds.top);
    if mode == Mode::Extend {
        monitors.retain(|monitor| {
            !monitor.primary && (monitor.bounds.left, monitor.bounds.top) != primary_origin
        });
    }
    monitors.sort_by(|a, b| {
        display_number(&a.device)
            .unwrap_or(u32::MAX)
            .cmp(&display_number(&b.device).unwrap_or(u32::MAX))
            .then_with(|| a.device.cmp(&b.device))
    });

    if let Ok(configured) = std::env::var("NOSCREEN_WINDOWS_OUTPUT") {
        let configured = configured.trim();
        if !configured.is_empty() {
            let id = display_number(configured);
            return monitors
                .into_iter()
                .find(|monitor| {
                    configured.eq_ignore_ascii_case(&monitor.device)
                        || id.is_some_and(|id| display_number(&monitor.device) == Some(id))
                })
                .with_context(|| {
                    if mode == Mode::Extend {
                        format!("Windows display {configured} is not an active extended monitor.")
                    } else {
                        format!("Windows display {configured} is not active.")
                    }
                });
        }
    }
    if mode == Mode::Extend {
        monitors.into_iter().next().context(
            "Windows Extend mode needs a secondary display enabled in Windows display settings.",
        )
    } else {
        monitors
            .into_iter()
            .find(|monitor| monitor.primary)
            .context("Windows did not report an active primary monitor")
    }
}

unsafe extern "system" fn collect_monitor(
    handle: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> BOOL {
    if let Ok(monitor) = read_monitor(handle) {
        // EnumDisplayMonitors receives the pointer to the live Vec in select_monitor.
        unsafe { &mut *(data as *mut Vec<Monitor>) }.push(monitor);
    }
    1
}

fn mirror_drivers() -> Vec<String> {
    let mut mirrors = Vec::new();
    for index in 0.. {
        let mut display = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // A null device name enumerates the top-level display devices.
        if unsafe { EnumDisplayDevicesW(ptr::null(), index, &mut display, 0) } == 0 {
            break;
        }
        if display.StateFlags & DISPLAY_DEVICE_MIRRORING_DRIVER != 0 {
            mirrors.push(device_name(&display.DeviceName));
        }
    }
    mirrors
}

fn device_name(name: &[u16]) -> String {
    let end = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end])
}

fn display_number(name: &str) -> Option<u32> {
    let name = name
        .strip_prefix(r"\\.\")
        .unwrap_or(name)
        .to_ascii_uppercase();
    name.strip_prefix("DISPLAY")
        .unwrap_or(&name)
        .parse()
        .ok()
        .filter(|&index| index != 0)
}

pub struct WindowsInput {
    monitor: Monitor,
    relative: (f64, f64),
    scroll: (f64, f64),
}

impl WindowsInput {
    pub fn new(mode: Mode) -> Result<Self> {
        Ok(Self {
            monitor: select_monitor(mode)?,
            relative: (0.0, 0.0),
            scroll: (0.0, 0.0),
        })
    }

    pub fn size(&mut self) -> Result<(u32, u32)> {
        let bounds = self.bounds()?;
        Ok((
            (bounds.right - bounds.left) as u32,
            (bounds.bottom - bounds.top) as u32,
        ))
    }

    pub fn apply(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Absolute { x, y } => {
                let bounds = self.bounds()?;
                // Both GDI and the mouse event use the virtual desktop's physical pixel space.
                let (left, top, width, height) = unsafe {
                    (
                        GetSystemMetrics(SM_XVIRTUALSCREEN),
                        GetSystemMetrics(SM_YVIRTUALSCREEN),
                        GetSystemMetrics(SM_CXVIRTUALSCREEN),
                        GetSystemMetrics(SM_CYVIRTUALSCREEN),
                    )
                };
                ensure!(
                    width > 0 && height > 0,
                    "Windows reported an empty virtual desktop."
                );
                let x =
                    normalized_coordinate(x, bounds.left, bounds.right - bounds.left, left, width);
                let y =
                    normalized_coordinate(y, bounds.top, bounds.bottom - bounds.top, top, height);
                send(&[mouse(
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    x,
                    y,
                    0,
                )])
            }
            Event::Relative { x, y } => {
                let dx = whole_units(x, &mut self.relative.0);
                let dy = whole_units(y, &mut self.relative.1);
                if dx != 0 || dy != 0 {
                    send(&[mouse(MOUSEEVENTF_MOVE, dx, dy, 0)])?;
                }
                Ok(())
            }
            Event::Button { code, pressed } => {
                let (down, up, data) = match code {
                    272 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
                    273 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
                    274 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
                    275 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, u32::from(XBUTTON1)),
                    276 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, u32::from(XBUTTON2)),
                    _ => bail!("Invalid evdev button code."),
                };
                send(&[mouse(if pressed { down } else { up }, 0, 0, data)])
            }
            Event::Scroll { x, y } => {
                // One wheel detent is 120 Win32 units or 15 logical scroll pixels.
                // Win32 vertical scrolling is positive up; the wire is positive down.
                const UNITS_PER_PIXEL: f64 = 120.0 / 15.0;
                let dx = whole_units(x * UNITS_PER_PIXEL, &mut self.scroll.0);
                let dy = whole_units(-y * UNITS_PER_PIXEL, &mut self.scroll.1);
                let horizontal = mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx as u32);
                let vertical = mouse(MOUSEEVENTF_WHEEL, 0, 0, dy as u32);
                match (dx != 0, dy != 0) {
                    (true, true) => send(&[horizontal, vertical]),
                    (true, false) => send(&[horizontal]),
                    (false, true) => send(&[vertical]),
                    (false, false) => Ok(()),
                }
            }
            Event::Key { code, pressed } => {
                if let Some(input) = keyboard(code, pressed) {
                    send(&[input])?;
                }
                Ok(())
            }
            Event::Reset => {
                self.relative = (0.0, 0.0);
                self.scroll = (0.0, 0.0);
                Ok(())
            }
        }
    }

    fn bounds(&self) -> Result<RECT> {
        let monitor = read_monitor(self.monitor.handle as HMONITOR)?;
        ensure!(
            monitor.device == self.monitor.device,
            "Windows changed the selected display."
        );
        Ok(monitor.bounds)
    }
}

fn normalized_coordinate(
    value: u16,
    origin: i32,
    size: i32,
    desktop_origin: i32,
    desktop_size: i32,
) -> i32 {
    let limit = i64::from(u16::MAX);
    let pixel = (i64::from(value) * i64::from(size - 1) + limit / 2) / limit;
    let offset = pixel + i64::from(origin) - i64::from(desktop_origin);
    // Aim for the middle of the Windows absolute-coordinate range for this pixel.
    (((offset * 65536) + 32768) / i64::from(desktop_size)).clamp(0, limit) as i32
}

fn whole_units(delta: f64, remainder: &mut f64) -> i32 {
    // Signed 16-bit units also fit the wheel delta reported in WM_MOUSEWHEEL.
    let total = *remainder + delta.clamp(f64::from(i16::MIN), f64::from(i16::MAX));
    let units = total.trunc();
    *remainder = total - units;
    units as i32
}

fn mouse(flags: MOUSE_EVENT_FLAGS, x: i32, y: i32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: x,
                dy: y,
                mouseData: data,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn keyboard(code: u16, pressed: bool) -> Option<INPUT> {
    let scan = match code {
        69 => 0xe045, // Num Lock is distinguished from Pause by Windows.
        1..=83 | 86..=88 => code,
        89 => 0x73,
        92 => 0x79,
        93 => 0x70,
        94 => 0x7b,
        95 | 121 => 0x7e,
        96 => 0xe01c,
        97 => 0xe01d,
        98 => 0xe035,
        99 => 0xe037,
        100 => 0xe038,
        102 => 0xe047,
        103 => 0xe048,
        104 => 0xe049,
        105 => 0xe04b,
        106 => 0xe04d,
        107 => 0xe04f,
        108 => 0xe050,
        109 => 0xe051,
        110 => 0xe052,
        111 => 0xe053,
        113 => 0xe020,
        114 => 0xe02e,
        115 => 0xe030,
        117 => 0x59,
        119 => 0, // Pause's E1-prefixed sequence cannot be represented with SendInput's scan flags.
        124 => 0x7d,
        125 => 0xe05b,
        126 => 0xe05c,
        127 | 139 => 0xe05d,
        158 => 0xe06a,
        159 => 0xe069,
        163 => 0xe019,
        164 => 0xe022,
        165 => 0xe010,
        166 => 0xe024,
        183..=193 => code - 183 + 0x64,
        194 => 0x76,
        _ => return None,
    };
    let mut flags = if pressed { 0 } else { KEYEVENTF_KEYUP };
    if scan != 0 {
        flags |= KEYEVENTF_SCANCODE;
        if scan & 0xff00 == 0xe000 {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
    }
    Some(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: if scan == 0 { VK_PAUSE } else { 0 },
                wScan: scan & 0xff,
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}

fn send(inputs: &[INPUT]) -> Result<()> {
    // SendInput reads the live slice and can return zero without setting a new error.
    let sent = unsafe {
        SetLastError(0);
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    if sent as usize == inputs.len() {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(0) {
        bail!("Windows did not accept remote input on the active desktop.");
    }
    Err(error).context("Send remote input to Windows")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_monitor_endpoints_land_inside_the_monitor() {
        assert_eq!(normalized_coordinate(0, -1920, 1920, -1920, 3840), 8);
        assert_eq!(
            normalized_coordinate(u16::MAX, -1920, 1920, -1920, 3840),
            32759
        );
        assert_eq!(normalized_coordinate(0, 0, 1920, -1920, 3840), 32776);
    }

    #[test]
    fn navigation_and_numpad_keys_keep_distinct_scan_codes() {
        let main_enter = keyboard(28, true).unwrap();
        let numpad_enter = keyboard(96, true).unwrap();
        let arrow_left = keyboard(105, false).unwrap();
        let numpad_left = keyboard(75, false).unwrap();
        // Constructors above always produce INPUT_KEYBOARD records.
        unsafe {
            assert_eq!(main_enter.Anonymous.ki.wScan, 0x1c);
            assert_eq!(main_enter.Anonymous.ki.dwFlags, KEYEVENTF_SCANCODE);
            assert_eq!(numpad_enter.Anonymous.ki.wScan, 0x1c);
            assert_eq!(
                numpad_enter.Anonymous.ki.dwFlags,
                KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY
            );
            assert_eq!(arrow_left.Anonymous.ki.wScan, 0x4b);
            assert_eq!(
                arrow_left.Anonymous.ki.dwFlags,
                KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
            );
            assert_eq!(numpad_left.Anonymous.ki.wScan, 0x4b);
            assert_eq!(
                numpad_left.Anonymous.ki.dwFlags,
                KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP
            );
        }
    }
}
