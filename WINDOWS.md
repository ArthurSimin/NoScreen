# NoScreen on Windows

## Install

1. Download `NoScreen-windows-x86_64.zip` from the [NoScreen releases page](https://github.com/ArthurSimin/NoScreen/releases) and extract it on a Windows 10 or 11 x64 PC.
2. Install [GStreamer 1.28.9 for MSVC x86_64](https://gstreamer.freedesktop.org/pkg/windows/1.28.9/msvc/gstreamer-1.0-msvc-x86_64-1.28.9.exe). Choose **Only runtime** from the installation type menu. The included `Install-GStreamer.ps1` helper can also download and verify this installer and set up the runtime for the current user.
3. Open `NoScreen.cmd` in the extracted folder. The launcher finds the runtime in the standard locations or uses `GSTREAMER_1_0_ROOT_MSVC_X86_64` for a custom installation. Set that variable to the GStreamer folder containing `bin` if needed.

To check the ZIP before extracting it, compare the output of `Get-FileHash .\NoScreen-windows-x86_64.zip -Algorithm SHA256` with the Windows ZIP entry in the release's `SHA256SUMS` file.

## Share a display

Choose **Mirror** to capture an active display. For **Extend**, connect a spare monitor or HDMI/DisplayPort dummy plug, or supply a signed Windows virtual display driver with its own installer. One source is the [Virtual Display Driver project](https://github.com/VirtualDrivers/Virtual-Display-Driver). Press **Win + P**, select **Extend**, and verify that the extra display is active under **Settings → System → Display** before selecting it in NoScreen. The ZIP includes the portable app and launcher. Install any virtual display driver separately.

For Wi-Fi, put the host and receiver on the same network and use the host's pairing link for the first connection. For an Android USB connection, add [Android SDK Platform Tools](https://developer.android.com/tools/releases/platform-tools) to your `PATH`, enable USB debugging on the phone, and authorize the PC. Verify the USB connection with `adb devices` before starting the session.

## Build from source

Use stable Rust with the `x86_64-pc-windows-msvc` toolchain and Visual Studio Build Tools with **Desktop development with C++**. Install **Runtime and development headers** in the GStreamer installer. The included setup script accepts `-Development` for the same installation type.

```powershell
$gst = "$env:LOCALAPPDATA\Programs\gstreamer\1.0\msvc_x86_64"
$env:Path = "$gst\bin;$env:Path"
$env:PKG_CONFIG = "$gst\bin\pkg-config.exe"
$env:PKG_CONFIG_PATH = "$gst\lib\pkgconfig"
cargo test --locked
cargo build --release --locked
```

Set `$gst` to the directory selected in the setup wizard. If the SDK provides `pkgconf.exe`, set `PKG_CONFIG` to that executable. Native CI checks that GStreamer exposes `d3d11screencapturesrc`, `d3d11videosink`, `h264parse`, and an H.264 encoder. Capturing an active display requires an interactive Windows desktop with a working graphics driver.
