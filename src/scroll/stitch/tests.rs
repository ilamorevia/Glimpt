//! 用可逐行还原的合成文档比较完整 BGRA，避免只有高度正确而拼接位置错误。

use super::*;
use StitchOutcome::*;

const WIDTH: u32 = 96;
const HEIGHT: u32 = 100;

fn document(y: u32, rows: u32, header: u32, footer: u32) -> CapturedImage {
    let mut bgra = Vec::new();
    for row in 0..header + rows + footer {
        for x in 0..WIDTH {
            let color = if row < header {
                [10, row as u8, x as u8, 255]
            } else if row >= header + rows {
                [20, (row - header - rows) as u8, x as u8, 255]
            } else {
                let line = row - header + y;
                let hash = (line ^ (x * 123)).wrapping_mul(2_654_435_761);
                [hash as u8, (hash >> 8) as u8, (hash >> 16) as u8, 255]
            };
            bgra.extend_from_slice(&color);
        }
    }
    CapturedImage {
        width: WIDTH,
        height: header + rows + footer,
        origin_x: -180,
        origin_y: 14,
        bgra,
    }
}

fn frame(y: u32) -> CapturedImage {
    document(y, HEIGHT, 0, 0)
}

fn assert_result(stitch: &ScrollStitcher, start: u32, end: u32, header: u32, footer: u32) {
    assert_eq!(stitch.bottom_up(), end < start);
    assert_eq!(stitch.viewport_top(), end.saturating_sub(start));
    let expected = document(start.min(end), HEIGHT + end.abs_diff(start), header, footer);
    let image = stitch.snapshot().unwrap();
    assert_eq!(image.height, expected.height);
    assert_eq!(image.origin_x, expected.origin_x);
    assert_eq!(image.origin_y, expected.origin_y);
    assert_eq!(image.width, expected.width);
    let mismatch = image
        .bgra
        .chunks(image.stride())
        .zip(expected.bgra.chunks(expected.stride()))
        .position(|(a, b)| a != b);
    assert_eq!(mismatch, None, "起点 {start}，终点 {end}，首个不一致的行号");
}

#[test]
fn trims_at_final_position_instead_of_farthest_point() {
    let mut stitch = ScrollStitcher::new();
    assert!(stitch.snapshot().is_none());
    // 每行高 10 像素：11～20 → 31～40 → 21～30 → 26～35。
    assert_eq!(stitch.push_frame(frame(100)), FirstFrame);
    for end in [150, 220, 300, 200, 250] {
        assert_eq!(stitch.push_frame(frame(end)), Changed);
        assert_result(&stitch, 100, end, 0, 0);
    }
}

#[test]
fn scrolls_up_crosses_origin_and_repeats_without_consuming_frame_quota() {
    let mut stitch = ScrollStitcher::new();
    assert_eq!(stitch.push_frame(frame(200)), FirstFrame);
    for end in [130, 70, 0, 200, 199, 201, 198, 200]
        .into_iter()
        .chain([193, 204].into_iter().cycle().take(34))
    {
        assert_eq!(stitch.push_frame(frame(end)), Changed);
        assert_result(&stitch, 200, end, 0, 0);
    }
}

#[test]
fn sticky_bars_appear_once_in_both_directions_and_after_reversing() {
    let mut stitch = ScrollStitcher::new();
    let view = |y| document(y, HEIGHT, 23, 12);
    assert_eq!(stitch.push_frame(view(160)), FirstFrame);
    for end in [220, 276, 200, 150, 65, 37, 120, 157, 158, 161, 160] {
        assert_eq!(stitch.push_frame(view(end)), Changed);
        assert_result(&stitch, 160, end, 23, 12);
    }
}

#[test]
fn jump_does_not_poison_last_known_endpoint_or_change_pixels() {
    let mut stitch = ScrollStitcher::new();
    stitch.push_frame(frame(100));
    stitch.push_frame(frame(170));
    for end in [420, 420, 340] {
        assert_eq!(stitch.push_frame(frame(end)), NoOverlap);
        assert_result(&stitch, 100, 170, 0, 0);
    }
    assert_eq!(stitch.push_frame(frame(210)), Changed);
    assert_result(&stitch, 100, 210, 0, 0);
}

#[test]
fn budget_clips_both_directions_and_can_be_reclaimed_after_overshoot() {
    assert_eq!(max_height_for_width(0), 0);
    assert_eq!(max_height_for_width(3840), 16_384);
    assert_eq!(max_height_for_width(8192), 8192);
    assert_eq!(max_height_for_width(u32::MAX), 0);
    let mut stitch = ScrollStitcher {
        max_height: 175,
        ..ScrollStitcher::new()
    };
    let view = |y| document(y, HEIGHT, 14, 11);
    stitch.push_frame(view(200));
    for (end, expected, outcome) in [
        (240, 240, Changed),
        (280, 250, Limit),
        (280, 250, Limit),
        (250, 250, Limit),
        (244, 244, Changed),
        (180, 180, Changed),
        (120, 150, Limit),
        (122, 150, Limit),
        (151, 151, Changed),
    ] {
        assert_eq!(stitch.push_frame(view(end)), outcome);
        assert_result(&stitch, 200, expected, 14, 11);
    }
}

#[test]
fn invalid_frames_and_size_changes_do_not_modify_the_reference() {
    let mut stitch = ScrollStitcher::new();
    let mut malformed = frame(0);
    malformed.bgra.pop();
    assert_eq!(stitch.push_frame(malformed.clone()), NoOverlap);
    assert!(stitch.image().is_none());
    assert_eq!(stitch.push_frame(frame(0)), FirstFrame);
    assert_eq!(stitch.push_frame(frame(0)), Unchanged);
    assert_eq!(stitch.push_frame(document(0, HEIGHT + 1, 0, 0)), NoOverlap);
    assert_eq!(stitch.push_frame(malformed), NoOverlap);
    assert_eq!(stitch.push_frame(frame(4)), Changed);
    assert_result(&stitch, 0, 4, 0, 0);
}

#[test]
fn cursor_and_small_hover_patch_do_not_create_false_motion() {
    let mut stitch = ScrollStitcher::new();
    stitch.push_frame(frame(0));
    let patch = |mut image: CapturedImage| {
        let stride = image.stride();
        for y in 10..19 {
            image.bgra[y * stride + 80..y * stride + 112].fill(255);
        }
        image
    };
    assert_eq!(stitch.push_frame(patch(frame(0))), Unchanged);
    assert_eq!(stitch.push_frame(patch(frame(2))), Changed);
    assert_result(&stitch, 0, 2, 0, 0);
}

#[test]
fn a_blinking_indicator_in_the_header_does_not_hide_the_sticky_bar() {
    let mut stitch = ScrollStitcher::new();
    stitch.push_frame(document(0, HEIGHT, 44, 14));
    let mut moved = document(85, HEIGHT, 44, 14);
    let stride = moved.stride();
    for y in 3..14 {
        moved.bgra[y * stride + 80..y * stride + 100].fill(255);
    }
    assert_eq!(stitch.push_frame(moved), Changed);
    assert_result(&stitch, 0, 85, 44, 14);
}

#[test]
fn ambiguous_patterns_and_flat_background_cannot_establish_overlap() {
    let mut stitch = ScrollStitcher::new();
    let repeated = |phase| {
        let mut image = frame(0);
        for (y, row) in image.bgra.chunks_mut(WIDTH as usize * 4).enumerate() {
            row.fill(((y + phase) % 10 * 17) as u8);
        }
        image
    };
    assert_eq!(stitch.push_frame(repeated(0)), FirstFrame);
    assert_eq!(stitch.push_frame(repeated(3)), NoOverlap);
    let mut flat = frame(0);
    flat.bgra.fill(255);
    assert_eq!(stitch.push_frame(flat), NoOverlap);
    assert_eq!(stitch.snapshot().unwrap().bgra, repeated(0).bgra);
}

#[test]
fn white_space_between_lines_is_not_mistaken_for_a_sticky_margin() {
    let text = |y: u32, rows: u32| {
        let mut image = document(y, rows, 0, 0);
        for (row, pixels) in image.bgra.chunks_mut(WIDTH as usize * 4).enumerate() {
            for (x, pixel) in pixels.chunks_mut(4).enumerate() {
                if (row as u32 + y) % 17 <= 6 || !(8..=80).contains(&x) || x % 3 == 0 {
                    pixel.fill(255);
                }
            }
        }
        image
    };
    let mut stitch = ScrollStitcher::new();
    stitch.push_frame(text(100, HEIGHT));
    for end in [101u32, 154, 217, 190, 115, 95, 43, 99, 101] {
        assert_eq!(stitch.push_frame(text(end, HEIGHT)), Changed);
        let expected = text(100.min(end), HEIGHT + end.abs_diff(100));
        assert!(
            stitch.snapshot().unwrap().bgra == expected.bgra,
            "终点 {end}"
        );
    }
}

#[test]
fn rendered_text_matches_original_pixels_after_scrolling_both_ways() {
    use crate::types::RectI;

    // 用系统字体在内存里绘制带行号的清单，同时覆盖真实字形、抗锯齿、重复前缀和行间留白。
    let rows = (1u32..=60)
        .map(|n| format!("{n:02}   Glimpt   {:08X}", n.wrapping_mul(2_654_435_761)))
        .collect::<Vec<_>>()
        .join("\n");
    let page = crate::pin::render_text_to_pin_image(&rows).unwrap();
    let crop = |y, h| {
        page.crop(RectI::from_xywh(0, y, page.width as i32, h))
            .unwrap()
    };
    let mut stitch = ScrollStitcher::new();
    let (start, height) = (220, 200);
    assert_eq!(stitch.push_frame(crop(start, height)), FirstFrame);
    for end in [221, 296, 405, 325, 255, 187, 80, 155, 220] {
        assert_eq!(stitch.push_frame(crop(end, height)), Changed, "终点 {end}");
        let expected = crop(start.min(end), height + (end - start).abs());
        assert!(
            stitch.snapshot().unwrap().bgra == expected.bgra,
            "终点 {end}"
        );
    }
}

#[test]
fn full_viewport_rollback_can_be_located_inside_upward_canvas() {
    let mut stitch = ScrollStitcher::new();
    let view = |y| document(y, HEIGHT, 20, 20);
    stitch.push_frame(view(320));
    for end in [250, 175, 100, 40, 180, 200, 180] {
        assert_eq!(stitch.push_frame(view(end)), Changed);
        assert_result(&stitch, 320, end, 20, 20);
    }
}

#[test]
fn duplicates_inside_canvas_are_not_a_unique_recovery_position() {
    let needle = frame(170);
    let mut canvas = document(0, 600, 0, 0);
    assert_eq!(matching::locate(&canvas, &needle, false), Some(170));
    let at = needle.stride() * 390;
    canvas.bgra[at..at + needle.bgra.len()].copy_from_slice(&needle.bgra);
    assert_eq!(matching::locate(&canvas, &needle, false), None);
}

#[test]
fn near_identical_patterns_without_matching_pixels_are_rejected() {
    let mut stitch = ScrollStitcher::new();
    stitch.push_frame(frame(0));
    let mut other = frame(37);
    for px in other.bgra.chunks_mut(4) {
        px[1] = px[1].wrapping_add(1);
    }
    assert_eq!(stitch.push_frame(other), NoOverlap);
    assert_result(&stitch, 0, 0, 0, 0);
}

#[test]
fn clipping_can_cross_the_start_and_flip_the_display_orientation() {
    let mut stitch = ScrollStitcher {
        max_height: 115,
        ..ScrollStitcher::new()
    };
    stitch.push_frame(frame(150));
    for (end, expected) in [(220, 165), (90, 135), (196, 165)] {
        assert_eq!(stitch.push_frame(frame(end)), Limit);
        assert_result(&stitch, 150, expected, 0, 0);
    }
    assert_eq!(stitch.push_frame(frame(150)), Changed);
    assert_result(&stitch, 150, 150, 0, 0);
}
