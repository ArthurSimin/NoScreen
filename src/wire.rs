use std::{
    fmt,
    io::{self, Read, Write},
    net::SocketAddr,
    str::FromStr,
};

use anyhow::{Context, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

pub const MAGIC: &[u8; 4] = b"NS03";
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
pub const VIDEO: u8 = 0;
pub const CONTROL: u8 = 1;
pub const ALLOW_INPUT: u8 = 1;
pub const ROTATABLE: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub width: u16,
    pub height: u16,
    pub fps: u8,
}

impl Format {
    pub fn fit_panel(width: u16, height: u16, refresh: u8) -> anyhow::Result<Self> {
        let (width, height) = (u32::from(width.max(height)), u32::from(width.min(height)));
        ensure!(height >= 2 && refresh != 0, "Invalid receiver display mode");
        // Fit within the encoder limits, rounding down to the even sizes required by H.264.
        let scale = (1920.0 / f64::from(width))
            .min(1080.0 / f64::from(height))
            .min(1.0);
        let width = (f64::from(width) * scale).round() as u16 & !1;
        let height = (f64::from(height) * scale).round() as u16 & !1;
        ensure!(width >= 2 && height >= 2, "Invalid receiver aspect ratio");
        Ok(Self {
            width,
            height,
            fps: refresh.min(60),
        })
    }

    pub fn header(self) -> [u8; 9] {
        let [w1, w2] = self.width.to_be_bytes();
        let [h1, h2] = self.height.to_be_bytes();
        [
            MAGIC[0], MAGIC[1], MAGIC[2], MAGIC[3], w1, w2, h1, h2, self.fps,
        ]
    }

    pub fn oriented(self, portrait: bool) -> Self {
        if (self.height > self.width) == portrait {
            self
        } else {
            Self {
                width: self.height,
                height: self.width,
                fps: self.fps,
            }
        }
    }

    pub fn from_dimensions(bytes: [u8; 5]) -> io::Result<Self> {
        let width = u16::from_be_bytes([bytes[0], bytes[1]]);
        let height = u16::from_be_bytes([bytes[2], bytes[3]]);
        let fps = bytes[4];
        if (2..=1920).contains(&width.max(height))
            && (2..=1080).contains(&width.min(height))
            && width.is_multiple_of(2)
            && height.is_multiple_of(2)
            && (1..=60).contains(&fps)
        {
            Ok(Self { width, height, fps })
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid display format",
            ))
        }
    }

    pub fn video_request(self, token: &[u8; 16], portrait: bool) -> [u8; 27] {
        let mut request = [0; 27];
        request[..4].copy_from_slice(MAGIC);
        request[4] = VIDEO;
        request[5..21].copy_from_slice(token);
        request[21..26].copy_from_slice(&self.header()[4..]);
        request[26] = u8::from(portrait);
        request
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Pairing {
    pub address: SocketAddr,
    pub token: [u8; 16],
    pub fingerprint: [u8; 32],
}

impl Pairing {
    pub fn new(address: SocketAddr, token: [u8; 16], fingerprint: [u8; 32]) -> Self {
        Self {
            address,
            token,
            fingerprint,
        }
    }

    pub fn at(self, address: SocketAddr) -> Self {
        Self { address, ..self }
    }
}

impl fmt::Debug for Pairing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pairing")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for Pairing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut credentials = [0; 48];
        credentials[..16].copy_from_slice(&self.token);
        credentials[16..].copy_from_slice(&self.fingerprint);
        write!(
            f,
            "noscreen://{}/{}",
            self.address,
            URL_SAFE_NO_PAD.encode(credentials)
        )
    }
}

impl FromStr for Pairing {
    type Err = anyhow::Error;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let (address, encoded) = input
            .trim()
            .strip_prefix("noscreen://")
            .and_then(|link| link.split_once('/'))
            .context("Invalid NoScreen pairing link")?;
        let address: SocketAddr = address.parse().context("Invalid pairing address")?;
        ensure!(
            address.port() > 0 && encoded.len() == 64,
            "Invalid pairing credentials"
        );
        let mut credentials = [0; 48];
        ensure!(
            URL_SAFE_NO_PAD.decode_slice(encoded, &mut credentials)? == 48,
            "Invalid pairing credentials"
        );
        let mut token = [0; 16];
        let mut fingerprint = [0; 32];
        token.copy_from_slice(&credentials[..16]);
        fingerprint.copy_from_slice(&credentials[16..]);
        Ok(Self::new(address, token, fingerprint))
    }
}

pub fn write_frame(mut output: impl Write, pts_us: u64, frame: &[u8]) -> io::Result<()> {
    if frame.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Oversized video frame",
        ));
    }
    if frame.is_empty() {
        return output.write_all(&[0; 4]);
    }
    let mut header = [0; 12];
    header[..4].copy_from_slice(&(frame.len() as u32).to_be_bytes());
    header[4..].copy_from_slice(&pts_us.to_be_bytes());
    output.write_all(&header)?;
    output.write_all(frame)
}

#[derive(Debug, PartialEq, Eq)]
pub enum VideoPacket {
    Heartbeat,
    Frame(u64, Vec<u8>),
    Format(Format),
}

pub fn write_format_change(mut output: impl Write, format: Format) -> io::Result<()> {
    let mut packet = [0xff; 9];
    packet[4..].copy_from_slice(&format.header()[4..]);
    output.write_all(&packet)
}

pub fn read_packet(mut input: impl Read) -> io::Result<VideoPacket> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    let length = u32::from_be_bytes(bytes);
    if length == u32::MAX {
        let mut format = [0; 5];
        input.read_exact(&mut format)?;
        return Format::from_dimensions(format).map(VideoPacket::Format);
    }
    let length = length as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Oversized video frame",
        ));
    }
    if length == 0 {
        return Ok(VideoPacket::Heartbeat);
    }
    let mut pts = [0; 8];
    input.read_exact(&mut pts)?;
    let mut frame = vec![0; length];
    input.read_exact(&mut frame)?;
    Ok(VideoPacket::Frame(u64::from_be_bytes(pts), frame))
}

pub fn read_frame(input: impl Read) -> io::Result<Option<(u64, Vec<u8>)>> {
    match read_packet(input)? {
        VideoPacket::Heartbeat => Ok(None),
        VideoPacket::Frame(pts, bytes) => Ok(Some((pts, bytes))),
        VideoPacket::Format(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a frame",
        )),
    }
}
