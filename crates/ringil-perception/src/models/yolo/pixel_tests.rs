//! Keep the previous image-library transform as an independent pixel oracle.

use std::time::Instant;

use image::RgbImage;
use image::imageops::FilterType;

use super::*;
use crate::{CameraFrame, PixelOrder};

fn reference(rgb: &RgbImage, side: u32) -> Result<Vec<f32>> {
    let (w, h) = rgb.dimensions();
    let scale = side as f32 / w.max(h) as f32;
    let width = (w as f32 * scale)
        .round()
        .to_u32()
        .context("invalid width")?
        .clamp(1, side);
    let height = (h as f32 * scale)
        .round()
        .to_u32()
        .context("invalid height")?
        .clamp(1, side);
    let resized =
        image::imageops::resize(rgb, width, height, FilterType::Triangle);
    let mut padded = RgbImage::from_pixel(side, side, image::Rgb([114; 3]));
    image::imageops::replace(
        &mut padded,
        &resized,
        i64::from((side - width) / 2),
        i64::from((side - height) / 2),
    );
    Ok((0..3)
        .flat_map(|channel| padded.as_raw().iter().skip(channel).step_by(3))
        .map(|&v| f32::from(v) / 255.0)
        .collect())
}

fn pattern(w: u32, h: u32) -> RgbImage {
    let mut seed = 4093u32;
    RgbImage::from_fn(w, h, |_, _| {
        image::Rgb(std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        }))
    })
}

#[test]
fn pixel_projection_matches_triangle_across_shape_and_stride_changes()
-> Result<()> {
    for side in [1, 7, 32, 63] {
        let mut input = ModelInput::new(side);
        let pointers = input.buffers();
        for (w, h) in [
            (1, 1),
            (1, 29),
            (53, 1),
            (side, side),
            (side, 3),
            (23, side),
            (3, 7),
            (19, 13),
            (119, 53),
            (41, 107),
            (8192, 1),
        ] {
            let rgb = pattern(w, h);
            let expected = reference(&rgb, side)?;
            input.prepare(CameraFrame::rgb(&rgb)?)?;
            assert_eq!(input.planes, expected, "RGB {w}×{h} to {side}");
            let mut padded = Vec::new();
            for row in rgb.rows() {
                for image::Rgb([r, g, b]) in row {
                    padded.extend([*b, *g, *r]);
                }
                padded.extend([0xff; 5]);
            }
            let frame =
                CameraFrame::new(w, h, w * 3 + 5, PixelOrder::Bgr, &padded)?;
            input.prepare(frame)?;
            assert_eq!(input.planes, expected, "BGR {w}×{h} to {side}");
            assert_eq!(input.buffers(), pointers);
        }
    }
    Ok(())
}

#[test]
fn hd_projection_keeps_scratch_and_matches_the_full_image() -> Result<()> {
    let rgb = pattern(1920, 1080);
    let frame = CameraFrame::rgb(&rgb)?;
    let mut input = ModelInput::new(640);
    let start = Instant::now();
    let expected = reference(&rgb, 640)?;
    let reference_elapsed = start.elapsed();
    input.prepare(frame)?;
    let pointers = input.buffers();
    let start = Instant::now();
    input.prepare(frame)?;
    let elapsed = start.elapsed();
    assert_eq!(input.buffers(), pointers);
    assert!(input.planes == expected);
    eprintln!(
        "1080p triangle oracle {reference_elapsed:?}, warm projection {elapsed:?}"
    );
    Ok(())
}
