use quark_es::spu::{ButtonHighlight, decode_spu_at};

// Independently hand-packed DVD sample. Top field codes 0,1,2,3. Bottom field 3,2,1,0.
// At 1024 ticks a two-column mapping starts at x=11 on the bottom scanline.
fn packet() -> Vec<u8> {
    let mut p = vec![0, 0, 0, 8, 0x45, 0x67, 0x76, 0x54];
    let first = p.len();
    p.extend([
        0, 0, 0, 0, 1, 3, 0x32, 0x10, 4, 0xfa, 0x50, 5, 0, 0xa0, 13, 0, 0x40, 5, 6, 0, 4, 0, 6,
        0xff,
    ]);
    let second = p.len();
    p[first + 3] = second as u8;
    p.extend([
        0, 1, 0, 0, 7, 0, 22, 0, 5, 0x20, 5, 0, 11, 0x65, 0x43, 0xff, 0xff, 0, 13, 0x98, 0x76,
        0x12, 0x34, 15, 255, 255, 255, 255,
    ]);
    let third = p.len();
    p[second + 3] = third as u8;
    p.extend([0, 2, 0, third as u8, 2, 255]);
    p[1] = p.len() as u8;
    p
}
#[test]
fn two_fields_timed_mapping_and_focus_use_absolute_inclusive_coordinates() {
    let p = packet();
    let im = decode_spu_at(&p, 1023).unwrap().unwrap();
    assert_eq!((im.x_start, im.y_start, im.width, im.height), (10, 4, 4, 2));
    assert_eq!(
        im.mapped_pixels(None),
        [0, 0x15, 0x2a, 0x3f, 0x3f, 0x2a, 0x15, 0]
    );
    let im = decode_spu_at(&p, 1024).unwrap().unwrap();
    assert_eq!(
        im.mapped_pixels(None),
        [0, 0x15, 0x2a, 0x3f, 0x3f, 0x5f, 0x4f, 0x64]
    );
    let focus = ButtonHighlight {
        x1: 12,
        x2: 12,
        y1: 4,
        y2: 5,
        mapping: 0xabcd_5678,
    };
    assert_eq!(
        im.mapped_pixels(Some(focus)),
        [0, 0x15, 0xb6, 0x3f, 0x3f, 0x5f, 0xc7, 0x64]
    );
    assert!(decode_spu_at(&p, 2048).unwrap().is_none());
}
#[test]
fn delayed_start_and_malformed_field_and_chain() {
    let mut p = packet();
    p[9] = 1;
    assert!(decode_spu_at(&p, 0).unwrap().is_none());
    p[11] = 7;
    assert!(decode_spu_at(&p, 1024).is_err());
    let mut p = packet();
    p[8 + 22] = 8;
    assert!(decode_spu_at(&p, 0).is_err());
}

#[test]
fn fields_can_follow_the_display_commands_in_reverse_order() {
    // A 2x2 rectangle. Commands start at byte four, the bottom field at 23 and top at 24.
    let p = [
        0, 25, 0, 4, 0, 0, 0, 4, 1, 5, 0, 0, 1, 0, 0, 1, 6, 0, 24, 0, 23, 255, 0, 0x67, 0x45,
    ];
    assert_eq!(decode_spu_at(&p, 0).unwrap().unwrap().pixels, [0, 1, 2, 3]);
}

#[test]
fn preparing_an_imported_snapshot_preserves_regional_opacity() {
    use quark_es::spu::{SpuEncodeConfig, encode_spu_with_color_changes};
    let snapshot = decode_spu_at(&packet(), 1024).unwrap().unwrap();
    let cfg = SpuEncodeConfig {
        x_start: snapshot.x_start,
        y_start: snapshot.y_start,
        width: snapshot.width,
        height: snapshot.height,
        colors: snapshot.colors,
        contrast: snapshot.contrast,
        forced: true,
        duration_ticks: None,
    };
    let encoded =
        encode_spu_with_color_changes(&snapshot.pixels, &cfg, snapshot.changes.clone()).unwrap();
    assert_eq!(
        decode_spu_at(&encoded, 0)
            .unwrap()
            .unwrap()
            .mapped_pixels(None),
        snapshot.mapped_pixels(None)
    );
}
