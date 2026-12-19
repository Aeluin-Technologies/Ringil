//! Borrow strided three-channel camera data for one synchronous inference.

use eyre::{ContextCompat, Result, ensure};
use image::RgbImage;

pub(crate) const MAX_AXIS: usize = 8192;

/// Byte sequence within each packed eight-bit pixel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    /// Red precedes green and blue.
    Rgb,
    /// Blue precedes green and red.
    Bgr,
}

/// Read-only three-channel image retaining the producer's row stride.
#[derive(Clone, Copy)]
pub struct CameraFrame<'a> {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) order: PixelOrder,
    step: usize,
    bytes: &'a [u8],
}

impl<'a> CameraFrame<'a> {
    /// Borrow exactly one image including the padding at the end of each row.
    ///
    /// # Errors
    /// Rejects axes outside 1 through 8192, undersized strides, byte-count
    /// mismatches and payloads exceeding 32 MiB.
    pub fn new(
        width: u32,
        height: u32,
        step: u32,
        order: PixelOrder,
        bytes: &'a [u8],
    ) -> Result<Self> {
        let width = usize::try_from(width)?;
        let height = usize::try_from(height)?;
        let step = usize::try_from(step)?;
        ensure!(
            (1..=MAX_AXIS).contains(&width) &&
                (1..=MAX_AXIS).contains(&height) &&
                step >= width * 3 &&
                bytes.len() <= 32 * 1024 * 1024 &&
                step.checked_mul(height) == Some(bytes.len()),
            "invalid camera dimensions, stride or byte count"
        );
        Ok(Self {
            width,
            height,
            step,
            order,
            bytes,
        })
    }

    /// Borrow a tightly packed RGB image without copying.
    ///
    /// # Errors
    /// Rejects stride overflow or dimensions outside [`Self::new`] limits.
    pub fn rgb(image: &'a RgbImage) -> Result<Self> {
        let step = image
            .width()
            .checked_mul(3)
            .context("RGB stride overflow")?;
        Self::new(
            image.width(),
            image.height(),
            step,
            PixelOrder::Rgb,
            image.as_raw(),
        )
    }

    /// The original payload includes padding and retains the camera channel
    /// order.
    pub fn as_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub(crate) fn row(self, index: usize) -> Result<&'a [[u8; 3]]> {
        ensure!(index < self.height, "camera row outside image");
        let start = index * self.step;
        let bytes = self
            .bytes
            .get(start..start + self.width * 3)
            .context("invalid camera row")?;
        Ok(bytes.as_chunks::<3>().0)
    }

    /// Only the optional asynchronous worker may outlive the borrowed frame.
    pub(crate) fn to_rgb(self) -> Result<RgbImage> {
        let mut bytes = Vec::with_capacity(self.width * self.height * 3);
        for y in 0..self.height {
            for &[a, b, c] in self.row(y)? {
                bytes.extend(if self.order == PixelOrder::Bgr {
                    [c, b, a]
                } else {
                    [a, b, c]
                });
            }
        }
        RgbImage::from_raw(
            self.width.try_into()?,
            self.height.try_into()?,
            bytes,
        )
        .context("invalid worker image")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_oversized_or_truncated_rows_and_excludes_padding()
    -> eyre::Result<()> {
        for (w, h, step) in [
            (0, 2, 4),
            (1, 0, 4),
            (3, 1, 8),
            (2, 1, 9),
            (1, 2, 3),
            (1, 1, u32::MAX),
            (8193, 1, 24579),
        ] {
            assert!(
                CameraFrame::new(w, h, step, PixelOrder::Rgb, &[0; 8])
                    .is_err()
            );
        }
        let bytes = [1, 2, 3, 44, 4, 5, 6, 77];
        let frame = CameraFrame::new(1, 2, 4, PixelOrder::Bgr, &bytes)?;
        assert_eq!(frame.to_rgb()?.as_raw(), &[3, 2, 1, 6, 5, 4]);
        let frame = CameraFrame::new(1, 2, 4, PixelOrder::Rgb, &bytes)?;
        assert_eq!(frame.to_rgb()?.as_raw(), &[1, 2, 3, 4, 5, 6]);
        assert!(frame.row(2).is_err());
        assert!(frame.row(usize::MAX).is_err());
        Ok(())
    }
}
