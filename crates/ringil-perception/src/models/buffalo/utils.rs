//! Image-related functions.

use eyre::{ContextCompat, Result};
use fast_image_resize::images::Image;
use fast_image_resize::{PixelType, ResizeOptions, Resizer};
use image::{DynamicImage, RgbImage, Rgba32FImage};
use ndarray::Array4;

// High-performance image resize using CPU SIMD instructions via
// fast_image_resize.
pub fn fast_resize(
    img: &DynamicImage,
    width: u32,
    height: u32,
) -> Result<RgbImage> {
    let rgb = img.to_rgb8();
    let src_image = Image::from_vec_u8(
        rgb.width(),
        rgb.height(),
        rgb.into_raw(),
        PixelType::U8x3,
    )?;

    let mut dst_image = Image::new(width, height, PixelType::U8x3);
    let mut resizer = Resizer::new();

    resizer.resize(&src_image, &mut dst_image, &ResizeOptions::default())?;

    RgbImage::from_raw(width, height, dst_image.into_vec())
        .context("Failed to reconstruct RgbImage after resize")
}

/// ONNX expects contiguous NCHW planes with values normalized to [-1, 1].
pub fn image_to_tensor_rgb(img: &RgbImage) -> Array4<f32> {
    let mut tensor =
        Array4::zeros((1, 3, img.height() as usize, img.width() as usize));
    for (channel, plane) in (0..3).zip(tensor.axis_iter_mut(ndarray::Axis(1)))
    {
        for (out, pixel) in plane
            .into_iter()
            .zip(img.as_raw().iter().skip(channel).step_by(3))
        {
            *out = (f32::from(*pixel) - 127.5) / 127.5;
        }
    }
    tensor
}

pub fn image_to_tensor_rgba32f(img: &Rgba32FImage) -> Array4<f32> {
    let mut tensor =
        Array4::zeros((1, 3, img.height() as usize, img.width() as usize));
    for (channel, plane) in (0..3).zip(tensor.axis_iter_mut(ndarray::Axis(1)))
    {
        for (out, pixel) in plane
            .into_iter()
            .zip(img.as_raw().iter().skip(channel).step_by(4))
        {
            *out = (*pixel - 0.5) / 0.5;
        }
    }
    tensor
}
