#!/usr/bin/env bash
set -euo pipefail

repo=https://github.com/ArthurSimin/NoScreen
desktop_id=io.noscreen.Host
prefix="${HOME:-}/.local"
data_home="${XDG_DATA_HOME:-}"
[[ $data_home = /* ]] || data_home="${HOME:-}/.local/share"
version=
source_build=false
skip_deps=false
runtime_elements=(appsink autovideosink decodebin h264parse x264enc ximagesrc pipewiresrc)

die() { printf 'NoScreen: %s\n' "$*" >&2; exit 1; }
note() { printf 'NoScreen: %s\n' "$*" >&2; }
has() { command -v "$1" >/dev/null 2>&1; }

usage() {
    cat <<'EOF'
Usage: bash install.sh [options]

  --source          Build the desktop host from source
  --version TAG     Install a specific vX.Y.Z release (default: latest)
  --skip-deps       Use the system packages already installed
  --prefix DIR      Install the binary into DIR/bin (default: ~/.local/bin)
  -h, --help        Show this help
EOF
}

while (( $# )); do
    case $1 in
        --source) source_build=true; shift ;;
        --skip-deps) skip_deps=true; shift ;;
        --version|--prefix)
            (( $# >= 2 )) || die "A value is required for $1."
            if [[ $1 == --version ]]; then
                version=$2
                [[ $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+([-+][A-Za-z0-9._-]+)?$ ]] || die "Use a release tag such as v0.1.0."
            else
                prefix=$2
            fi
            shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) die "Unknown option '$1'. Run with --help." ;;
    esac
done

[[ $(uname -s) == Linux ]] || die 'The host requires Linux.'
[[ -n ${HOME:-} && $prefix = /* && $prefix != / && $prefix != *[[:cntrl:]]* ]] || die 'Set HOME and use an absolute installation prefix.'
[[ $data_home != *[[:cntrl:]]* ]] || die 'The desktop data path contains control characters.'

for tool in install mktemp tar sha256sum; do
    has "$tool" || die "Install $tool and run the installer again."
done

work=$(mktemp -d)
pending=
cleanup() {
    [[ -z $pending ]] || rm -f -- "$pending"
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

architecture=$(uname -m)
case $architecture in
    amd64) architecture=x86_64 ;;
    arm64) architecture=aarch64 ;;
esac
if ! $source_build; then
    libc=$(getconf GNU_LIBC_VERSION 2>/dev/null || true)
    if [[ $architecture != x86_64 && $architecture != aarch64 ]]; then
        note "No prebuilt host for $architecture. Building from source."
        source_build=true
    elif [[ ! $libc =~ ^glibc\ ([0-9]+)\.([0-9]+) ]] ||
         (( BASH_REMATCH[1] < 2 || (BASH_REMATCH[1] == 2 && BASH_REMATCH[2] < 35) )); then
        note 'The prebuilt host requires glibc 2.35 or newer. Building from source.'
        source_build=true
    fi
fi

download() {
    if has curl; then
        curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' --retry 2 --output "$2" "$1"
    elif has wget; then
        wget --quiet --https-only --output-document="$2" "$1"
    else
        die 'Install curl or wget to download a NoScreen release.'
    fi
}

fetch_release() {
    local asset=$1 base="$repo/releases/latest/download" checksum
    [[ -z $version ]] || base="$repo/releases/download/$version"
    download "$base/SHA256SUMS" "$work/SHA256SUMS" && download "$base/$asset" "$work/$asset" ||
        die "Could not download ${version:-the latest release}. See $repo/releases."
    checksum=$(awk -v file="$asset" '$2 == file { print $1 }' "$work/SHA256SUMS")
    [[ $checksum =~ ^[[:xdigit:]]{64}$ ]] || die "Could not find a SHA-256 checksum for $asset."
    (cd -- "$work" && printf '%s  %s\n' "$checksum" "$asset" | sha256sum -c -) || die 'Release checksum verification failed.'
    tar -xzf "$work/$asset" -C "$work"
}

checkout=
binary=
if $source_build; then
    script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
    if [[ -z $version && -f $script_dir/Cargo.toml && -f $script_dir/src/main.rs && -f $script_dir/$desktop_id.desktop ]]; then
        checkout=$script_dir
    else
        fetch_release NoScreen-source.tar.gz
        checkout=$work/NoScreen-source
    fi
    app_files=$checkout
else
    archive="NoScreen-linux-$architecture"
    fetch_release "$archive.tar.gz"
    app_files=$work/$archive
    binary=$app_files/noscreen
fi

has_plugin() { has gst-inspect-1.0 && gst-inspect-1.0 "$1" >/dev/null 2>&1; }
has_h264_decoder() { has_plugin avdec_h264 || has_plugin openh264dec; }

runtime_dependencies() {
    local element
    has adb && has fc-match || return 1
    for element in "${runtime_elements[@]}"; do
        has_plugin "$element" || return 1
    done
    has_h264_decoder || return 1
    if has ldconfig && getconf GNU_LIBC_VERSION >/dev/null 2>&1; then
        local libraries
        libraries=$(ldconfig -p 2>/dev/null) || return 1
        [[ $libraries == *libvulkan.so.1* ]] || return 1
    fi
    [[ -z $binary ]] || "$binary" --help >/dev/null 2>&1
}

build_dependencies() {
    has cc && has c++ && has pkg-config &&
        pkg-config --exists gstreamer-1.0 gstreamer-app-1.0 fontconfig wayland-client xcb xkbcommon xkbcommon-x11
}

install_dependencies() {
    local distro= like= manager= extra_encoder= extra_decoder= line value os_release
    local -a install_cmd runtime build admin=()
    os_release=/etc/os-release
    [[ -r $os_release ]] || os_release=/usr/lib/os-release
    if [[ -r $os_release ]]; then
        while IFS='=' read -r line value; do
            value=${value//\"/}
            value=${value//\'/}
            case $line in
                ID) distro=$value ;;
                ID_LIKE) like=$value ;;
            esac
        done < "$os_release"
    fi
    case " $distro $like " in
        *' debian '*|*' ubuntu '*) manager=apt-get ;;
        *' arch '*) manager=pacman ;;
        *' fedora '*|*' rhel '*) manager=dnf ;;
        *' suse '*|*' opensuse '*|*' opensuse-tumbleweed '*|*' opensuse-leap '*) manager=zypper ;;
        *' alpine '*) manager=apk ;;
        *' void '*) manager=xbps-install ;;
    esac

    if [[ -e /run/ostree-booted || -z $manager ]] || ! has "$manager"; then
        note "Install the system dependencies manually for ${distro:-this distribution}. See $repo/blob/HEAD/INSTALL.md."
        return 1
    fi

    case $manager in
        apt-get)
            install_cmd=(apt-get install -y --no-install-recommends)
            runtime=(adb fontconfig libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1
                pipewire xdg-desktop-portal gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good
                gstreamer1.0-x gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-pipewire
                gstreamer1.0-libav)
            build=(build-essential pkg-config libfontconfig1-dev libwayland-dev libxcb1-dev libxkbcommon-dev
                libxkbcommon-x11-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev)
            ;;
        pacman)
            install_cmd=(pacman -S --needed --noconfirm)
            runtime=(android-tools fontconfig libxcb libxkbcommon libxkbcommon-x11 wayland vulkan-icd-loader
                pipewire xdg-desktop-portal gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad
                gst-plugins-ugly gst-plugin-pipewire gst-libav)
            build=(base-devel gst-plugins-base-libs)
            ;;
        dnf)
            install_cmd=(dnf install -y)
            runtime=(android-tools fontconfig libxcb libxkbcommon libxkbcommon-x11 libwayland-client vulkan-loader
                pipewire xdg-desktop-portal gstreamer1 gstreamer1-plugins-base gstreamer1-plugins-good
                gstreamer1-plugins-bad-free pipewire-gstreamer)
            build=(gcc gcc-c++ make pkgconf-pkg-config fontconfig-devel wayland-devel libxcb-devel
                libxkbcommon-devel libxkbcommon-x11-devel gstreamer1-devel gstreamer1-plugins-base-devel)
            extra_encoder=gstreamer1-plugins-ugly
            extra_decoder=gstreamer1-plugin-openh264
            ;;
        zypper)
            install_cmd=(zypper --non-interactive install --no-recommends)
            runtime=(android-tools fontconfig libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1
                pipewire xdg-desktop-portal gstreamer gstreamer-plugins-base gstreamer-plugins-good
                gstreamer-plugins-bad gstreamer-plugins-ugly gstreamer-plugin-pipewire)
            build=(gcc gcc-c++ make pkg-config fontconfig-devel wayland-devel libxcb-devel
                libxkbcommon-devel libxkbcommon-x11-devel gstreamer-devel gstreamer-plugins-base-devel)
            extra_encoder=gstreamer-plugins-ugly-orig-addon
            extra_decoder=gstreamer-plugins-libav
            ;;
        apk)
            install_cmd=(apk add)
            runtime=(android-tools fontconfig libxcb libxkbcommon libxkbcommon-x11 wayland-libs-client vulkan-loader
                pipewire xdg-desktop-portal gstreamer-tools gst-plugins-base gst-plugins-good gst-plugins-bad
                gst-plugins-ugly gst-plugin-pipewire gst-libav)
            build=(build-base pkgconf fontconfig-dev wayland-dev libxcb-dev libxkbcommon-dev gstreamer-dev gst-plugins-base-dev)
            ;;
        xbps-install)
            install_cmd=(xbps-install -Sy)
            runtime=(android-tools fontconfig libxcb libxkbcommon libxkbcommon-x11 wayland Vulkan-Loader
                pipewire xdg-desktop-portal gstreamer1 gst-plugins-base1 gst-plugins-good1 gst-plugins-bad1
                gst-plugins-ugly1 gstreamer1-pipewire gst-libav)
            build=(base-devel pkg-config fontconfig-devel wayland-devel libxcb-devel libxkbcommon-devel
                gstreamer1-devel gst-plugins-base1-devel)
            ;;
    esac

    if (( EUID != 0 )); then
        if has sudo; then
            admin=(sudo)
        elif has doas; then
            admin=(doas)
        else
            note 'Install the required system packages as an administrator, then run with --skip-deps.'
            return 1
        fi
    fi
    note "Installing system dependencies using $manager."
    if $source_build; then
        runtime+=("${build[@]}")
    fi
    if [[ $manager == apt-get ]]; then
        "${admin[@]}" apt-get update || return 1
    fi
    "${admin[@]}" "${install_cmd[@]}" "${runtime[@]}" || return 1
    if [[ -n $extra_encoder ]] && ! has_plugin x264enc; then
        "${admin[@]}" "${install_cmd[@]}" "$extra_encoder" || note 'The optional repository for x264enc may be missing. See INSTALL.md.'
    fi
    if [[ -n $extra_decoder ]] && ! has_h264_decoder; then
        "${admin[@]}" "${install_cmd[@]}" "$extra_decoder" || note 'Install a GStreamer H.264 decoder to use the Linux viewer.'
    fi
}

if ! $skip_deps && { ! runtime_dependencies || { $source_build && ! build_dependencies; }; }; then
    install_dependencies || note "Some system packages could not be installed. See $repo/blob/HEAD/INSTALL.md."
fi

if $source_build; then
    build_dependencies || die 'Install the C/C++ toolchain, pkg-config and the development libraries in INSTALL.md.'
    export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
    has cargo && has rustc || die 'Install the stable Rust toolchain with your package manager or https://rustup.rs/ and retry.'
    rust_host=$(rustc -vV | awk '$1 == "host:" { print $2 }')
    if [[ $rust_host == *-musl && -z ${CARGO_ENCODED_RUSTFLAGS:-} ]]; then
        export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-feature=-crt-static"
    fi
    target_dir=${CARGO_TARGET_DIR:-$checkout/target}
    [[ $target_dir = /* ]] || target_dir=$PWD/$target_dir
    note 'Building the NoScreen desktop host. This can take several minutes.'
    cargo build --release --locked --manifest-path "$checkout/Cargo.toml" --target-dir "$target_dir" --target "$rust_host" --bin noscreen
    binary=$target_dir/$rust_host/release/noscreen
fi

[[ -x $binary && -f $app_files/$desktop_id.desktop && -f $app_files/assets/logo.png ]] || die 'The installation files are incomplete.'
"$binary" --help >/dev/null || die 'The host cannot start on this system. Check its libraries or try --source.'

for element in "${runtime_elements[@]}"; do
    has_plugin "$element" || note "GStreamer element '$element' is unavailable. See INSTALL.md for the plugin packages."
done
has_h264_decoder || note 'The Linux viewer needs a GStreamer H.264 decoder such as avdec_h264 or openh264dec.'
has adb || note 'ADB is unavailable. USB mode requires the Android platform tools.'

write_file() {
    local mode=$1 source=$2 destination=$3 folder
    folder=$(dirname -- "$destination")
    mkdir -p -- "$folder"
    pending=$(mktemp "$folder/.noscreen.XXXXXXXX")
    install -m "$mode" -- "$source" "$pending"
    mv -fT -- "$pending" "$destination"
    pending=
}

destination=$prefix/bin/noscreen
# Escape the path for both the key-value parser and the Exec argument parser.
desktop_exec=${destination//\\/\\\\\\\\}
desktop_exec=${desktop_exec//\"/\\\\\"}
desktop_exec=${desktop_exec//\$/\\\\\$}
desktop_exec=${desktop_exec//\`/\\\\\`}
desktop_exec=${desktop_exec//%/%%}
while IFS= read -r line || [[ -n $line ]]; do
    if [[ $line == Exec=* ]]; then
        printf 'Exec="%s"\n' "$desktop_exec"
    else
        printf '%s\n' "$line"
    fi
done < "$app_files/$desktop_id.desktop" > "$work/$desktop_id.desktop"

write_file 0755 "$binary" "$destination"
write_file 0644 "$app_files/assets/logo.png" "$data_home/icons/hicolor/256x256/apps/$desktop_id.png"
write_file 0644 "$work/$desktop_id.desktop" "$data_home/applications/$desktop_id.desktop"

printf 'Installed NoScreen to %s\nOpen NoScreen from your application menu or run:\n  ' "$destination"
printf '%q\n' "$destination"
