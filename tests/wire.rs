use std::io::Cursor;

use noscreen::wire::{Format, MAX_FRAME, Pairing, read_frame, write_frame};

#[test]
fn pairing_link_contains_the_endpoint_and_credentials() {
    let pairing = Pairing::new("192.168.0.13:7400".parse().unwrap(), [3; 16], [4; 32]);
    let parsed: Pairing = pairing.to_string().parse().unwrap();
    assert_eq!(parsed, pairing);
    assert!(
        "noscreen://192.168.0.13:7400/too-short"
            .parse::<Pairing>()
            .is_err()
    );
}

#[test]
fn stream_header_identifies_the_resolution_and_frame_rate() {
    let format = Format {
        width: 1280,
        height: 720,
        fps: 30,
    };
    assert_eq!(format.header(), *b"NS03\x05\x00\x02\xd0\x1e");
}

#[test]
fn frames_and_heartbeats_can_share_the_stream() {
    let mut stream = Vec::new();
    write_frame(&mut stream, 16_667, &[0, 0, 0, 1, 0x65]).unwrap();
    write_frame(&mut stream, 0, &[]).unwrap();
    let mut stream = Cursor::new(stream);
    assert_eq!(
        read_frame(&mut stream).unwrap(),
        Some((16_667, vec![0, 0, 0, 1, 0x65]))
    );
    assert!(read_frame(&mut stream).unwrap().is_none());
}

#[test]
fn rejects_an_oversized_frame_before_allocating() {
    let size = ((MAX_FRAME + 1) as u32).to_be_bytes();
    assert!(read_frame(&mut Cursor::new(size)).is_err());
}

#[test]
fn the_lg_panel_gets_its_native_ultrawide_mode() {
    assert_eq!(
        Format::fit_panel(720, 1600, 60).unwrap(),
        Format {
            width: 1600,
            height: 720,
            fps: 60
        }
    );
}

#[test]
fn high_resolution_panels_keep_their_shape_and_use_even_dimensions() {
    assert_eq!(
        Format::fit_panel(1440, 3200, 120).unwrap(),
        Format {
            width: 1920,
            height: 864,
            fps: 60
        }
    );
}

#[test]
fn rejects_invalid_panel_dimensions() {
    assert!(Format::fit_panel(0, 720, 60).is_err());
    assert!(Format::fit_panel(720, 1600, 0).is_err());
}

#[test]
fn portrait_uses_the_same_pixels_with_axes_swapped() {
    let panel = Format::fit_panel(720, 1600, 60).unwrap();
    assert_eq!(
        panel.oriented(true),
        Format {
            width: 720,
            height: 1600,
            fps: 60
        }
    );
    assert_eq!(panel.oriented(true).oriented(false), panel);
}

#[test]
fn a_format_change_resets_video_dimensions_without_reconnecting() {
    use noscreen::wire::{VideoPacket, read_packet, write_format_change};
    let portrait = Format {
        width: 720,
        height: 1600,
        fps: 60,
    };
    let mut stream = Vec::new();
    write_format_change(&mut stream, portrait).unwrap();
    write_frame(&mut stream, 0, &[0, 0, 1, 0x65]).unwrap();
    let mut stream = Cursor::new(stream);
    assert_eq!(
        read_packet(&mut stream).unwrap(),
        VideoPacket::Format(portrait)
    );
    assert_eq!(
        read_packet(&mut stream).unwrap(),
        VideoPacket::Frame(0, vec![0, 0, 1, 0x65])
    );
}
