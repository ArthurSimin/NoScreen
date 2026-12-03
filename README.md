# NoScreen

Turn an Android phone or a spare Linux or Windows computer into a second display. NoScreen uses a Rust and GPUI desktop app, a native Android receiver, and H.264 video over TLS. It supports Wi-Fi and Android USB connections.

## Install on Linux

```sh
curl -fsSL https://raw.githubusercontent.com/ArthurSimin/NoScreen/HEAD/install.sh -o install-noscreen.sh
bash install-noscreen.sh
```

Open **NoScreen** from the application menu. The installer verifies the release checksum and installs the launcher and icon for the current user. It uses a native build when a compatible release binary is unavailable. See [supported distributions, dependencies, and uninstall instructions](INSTALL.md).

To build and run from a checkout with the dependencies already installed, use `cargo run --locked`.

## Install and connect the receiver

Install `NoScreen.apk` from the [release page](https://github.com/ArthurSimin/NoScreen/releases/latest). To build it yourself, install JDK 17 or later, Android SDK platform 35, and Android build-tools 35.0.0. The app supports Android 6.0 and later.

```sh
./android/build.sh
adb -d install -r android/build/NoScreen.apk
```

- **USB.** Connect one Android phone with USB debugging authorized, then choose **USB cable → Start session** on the PC. NoScreen opens the Android receiver over an ADB tunnel. Wi-Fi and USB tethering can stay off.
- **Wi-Fi.** Select **Wi-Fi → Start session** on the PC. Computers sharing over NoScreen appear under **Nearby PCs** on Android and on other Linux computers running NoScreen. For the first connection, copy the host’s pairing link and paste it into the receiver. The receiver verifies the host certificate before sending credentials. Share the link only with devices you want to authorize. **Reset Wi-Fi pairing** on the stopped host revokes existing links.
- **Auto-connect.** Enable **Connect automatically** in Android settings or **Auto-connect** in the Linux **Nearby PCs** tab. When the preferred paired host is sharing on the LAN, the receiver can reconnect using its current address and port. Discovery requires multicast DNS on the local network. Manual pairing works when multicast is blocked.

## Use your phone as a controller

Select **Allow remote control** before starting the host session. Input travels over a separate authenticated channel from the video. Tap with three fingers to open Android settings. Android **Back** also opens settings during a session.

- **Direct touch** places the pointer on the streamed display. Tap to click and drag with one finger. Tap with two fingers to right-click or swipe with two fingers to scroll.
- **Touchpad** moves the pointer relative to its current position. Settings provide touchpad speed and allow touch input to be disabled.
- **External mouse and keyboard** forward clicks, scrolling, and supported keys from peripherals connected to the phone. Either input type can be disabled independently.
- **Display orientation** follows the phone by default. Lock the receiver to portrait or landscape in settings. Plasma Extend rotates the existing virtual display and retains its windows. Other capture modes keep the host’s layout while the receiver rotates.
- **Frame buffering** defaults to 8 ms. Choose the zero-buffer mode for quicker feedback or 16 ms for uneven Wi-Fi. Frame rate and end-to-end latency depend on the capture backend, device, and connection.

## Linux display modes

| Session | Extend | Mirror and input |
| --- | --- | --- |
| KDE Plasma Wayland | Creates a virtual monitor matching the receiver. `kscreen-doctor` enables live rotation. | KWin capture and remote input. |
| Other Wayland | Requires a ScreenCast portal backend that advertises virtual sources. | The portal prompts for display sharing. Allowing input also requires the RemoteDesktop portal and desktop consent. |
| X11 | Enable a spare RandR output first, then set `NOSCREEN_X11_OUTPUT` to its name. | Captures the X11 desktop. Remote input uses XTEST. The GPUI window needs Vulkan presentation support. |

**Auto** negotiates the panel’s aspect ratio and refresh rate up to 60 fps within 1920 × 1080, including portrait. Mirroring may add borders when the displays have different proportions. NoScreen prefers VA-API encoding when it works and falls back to x264. Set `NOSCREEN_SOFTWARE_ENCODING=1` to force x264. Set `NOSCREEN_BIND_IP` if Wi-Fi discovery or the manual link picks the wrong network interface.

## Terminal commands

```sh
noscreen serve usb extend native --control
noscreen serve wifi mirror
noscreen serve usb test
noscreen view -
cargo test --locked
```

`noscreen view -` reads a paired host’s link from standard input.

## Windows and spare computers

See [Windows setup](WINDOWS.md) for the portable host and receiver. Windows Extend shares an active second output, including an output provided by a separately installed virtual display driver.

On a spare notebook, open **Nearby PCs** and pair with the host over Wi-Fi or Ethernet. Enable **Full screen on connect** to use the entire display. On Android, open **Gesture tips** from the home screen or session settings.
