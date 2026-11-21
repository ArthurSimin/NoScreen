# Install NoScreen for Linux

Run these commands as your desktop user.

```sh
curl -fsSL https://raw.githubusercontent.com/ArthurSimin/NoScreen/HEAD/install.sh -o install-noscreen.sh
bash install-noscreen.sh
```

The installer verifies the latest [release](https://github.com/ArthurSimin/NoScreen/releases) against its SHA-256 manifest and adds **NoScreen** to the application menu. The binary goes in `~/.local/bin`. The launcher and icon go in `$XDG_DATA_HOME` or `~/.local/share`. Run the same command to update, or pass `--version v0.2.0` to select a specific published tag.

The prebuilt host needs an x86-64 or ARM64 system with glibc 2.35 or newer. On older glibc, musl, and other architectures, the installer attempts a native build using the matching release source. Install a current stable Rust toolchain for a source build. The native build also needs desktop libraries and a platform supported by Rust and GPUI. Coverage depends on the distribution's packages and graphics stack.

## System packages

The installer uses `/etc/os-release` to choose a package manager and invokes `sudo` or `doas` when it needs missing system packages. Pass `--skip-deps` to use the packages you already installed. Choose the native package names for your distribution when managing dependencies manually.

| Distribution family | Package manager | Repository requirements |
| --- | --- | --- |
| Debian, Ubuntu, Linux Mint, Pop!_OS | `apt-get` | On Ubuntu derivatives, enable the Universe repository if a multimedia package is unavailable. |
| Arch, CachyOS, EndeavourOS, Manjaro | `pacman` | Bring the system up to date if the package database points to unavailable versions. |
| Fedora and derivatives | `dnf` | The `x264enc` software encoder is in `gstreamer1-plugins-ugly` from [RPM Fusion Free](https://rpmfusion.org/Configuration). |
| openSUSE | `zypper` | If `x264enc` is missing, use `gstreamer-plugins-ugly-orig-addon` from a repository carrying the codecs, such as [Packman](https://en.opensuse.org/Additional_package_repositories#Packman). |
| Alpine | `apk` | Enable Community and use a native musl Rust toolchain. |
| Void | `xbps-install` | Use the native toolchain for your glibc or musl installation. |

On immutable systems and distributions that use other package managers, add the libraries using your distribution's normal system configuration, then run `bash install-noscreen.sh --skip-deps`.

- Install GStreamer 1.x, its App library and `gst-inspect-1.0`, plus the base, good, bad and ugly plugins. NoScreen uses `appsink`, `h264parse`, `x264enc`, and `ximagesrc` on X11 or `pipewiresrc` on Wayland. Run `gst-inspect-1.0 ELEMENT` to check whether an element is available.
- The Linux receiver uses GStreamer `decodebin`, `autovideosink`, and an H.264 decoder such as `avdec_h264` (GStreamer Libav) or `openh264dec` (GStreamer OpenH264).
- The desktop app uses Vulkan, Fontconfig, XCB, XKB including X11 support, and the Wayland client libraries. Use a Vulkan driver compatible with your GPU.
- Wayland capture needs PipeWire and your desktop environment's ScreenCast portal backend where portal capture is used. USB mode needs ADB (`adb` or `android-tools`), a phone authorized for USB debugging, and any USB device access rules required by your distribution.
- A source build additionally needs a C/C++ toolchain, `pkg-config`, and development packages for `gstreamer-1.0`, `gstreamer-app-1.0`, `fontconfig`, `wayland-client`, `xcb`, `xkbcommon`, and `xkbcommon-x11`.

## Build the Linux host from source

Pass `--source` to compile even when a prebuilt host is available. From a source checkout, run the same installer next to `Cargo.toml`.

```sh
git clone https://github.com/ArthurSimin/NoScreen.git
cd NoScreen
bash install.sh --source
```

Source builds use the current release or the selected `--version` when the installer is outside a checkout. The installer uses the existing Rust toolchain. To configure one, use your package manager or [rustup](https://rustup.rs/).

## Install the Android receiver

Build and install the Android app using the [receiver instructions](https://github.com/ArthurSimin/NoScreen/blob/HEAD/README.md#install-and-connect-the-receiver).

## Uninstall the Linux host

```sh
data_home=${XDG_DATA_HOME:-$HOME/.local/share}
rm -f "$HOME/.local/bin/noscreen" \
  "$data_home/applications/io.noscreen.Host.desktop" \
  "$data_home/icons/hicolor/256x256/apps/io.noscreen.Host.png"
```

If you passed `--prefix`, remove `noscreen` from that prefix's `bin` directory.
