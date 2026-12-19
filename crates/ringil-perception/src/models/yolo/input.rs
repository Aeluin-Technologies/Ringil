//! Separable triangle projection with one intermediate scanline per detector.

use std::ops::Range;

use eyre::{ContextCompat, Result};
use num_traits::ToPrimitive;

use super::Letterbox;
use crate::frame::MAX_AXIS;
use crate::{CameraFrame, PixelOrder};

struct Axis {
    spans: Vec<(usize, Range<usize>)>,
    weights: Vec<f32>,
}

impl Axis {
    fn new(side: usize) -> Self {
        // Each filter covers at most twice the reduction ratio plus two edge
        // pixels.
        Self {
            spans: Vec::with_capacity(side),
            weights: Vec::with_capacity(2 * (MAX_AXIS + side)),
        }
    }

    fn set(&mut self, source: usize, target: usize) -> Result<()> {
        self.spans.clear();
        self.weights.clear();
        let scale = source as f32 / target as f32;
        let radius = scale.max(1.0);
        for pixel in 0..target {
            let at = (pixel as f32 + 0.5) * scale;
            let first = (at - radius)
                .floor()
                .max(0.0)
                .to_usize()
                .context("invalid kernel start")?;
            let end = (at + radius)
                .ceil()
                .to_usize()
                .context("invalid kernel end")?
                .min(source);
            let start = self.weights.len();
            self.weights.extend((first..end).map(|p| {
                let distance = ((p as f32 - (at - 0.5)) / radius).abs();
                (1.0 - distance).max(0.0)
            }));
            let window = self
                .weights
                .get_mut(start..)
                .context("invalid kernel window")?;
            let mass: f32 = window.iter().sum();
            eyre::ensure!(mass > 0.0, "empty triangle kernel");
            for w in window {
                *w /= mass;
            }
            self.spans.push((first, start..self.weights.len()));
        }
        Ok(())
    }

    fn taps(&self, index: usize) -> Result<(usize, &[f32])> {
        let (first, span) = self.spans.get(index).context("missing kernel")?;
        Ok((
            *first,
            self.weights.get(span.clone()).context("invalid kernel")?,
        ))
    }
}

pub(super) struct ModelInput {
    side: usize,
    shape: (usize, usize),
    x: Axis,
    y: Axis,
    line: Vec<[f32; 3]>,
    pub(super) planes: Vec<f32>,
}

impl ModelInput {
    pub(super) fn new(side: u32) -> Self {
        let side = side as usize;
        Self {
            side,
            shape: (0, 0),
            x: Axis::new(side),
            y: Axis::new(side),
            line: vec![[0.0; 3]; MAX_AXIS],
            planes: vec![0.0; 3 * side * side],
        }
    }

    #[cfg(test)]
    pub(super) fn buffers(&self) -> [*const (); 6] {
        [
            self.planes.as_ptr().cast(),
            self.line.as_ptr().cast(),
            self.x.spans.as_ptr().cast(),
            self.x.weights.as_ptr().cast(),
            self.y.spans.as_ptr().cast(),
            self.y.weights.as_ptr().cast(),
        ]
    }

    pub(super) fn prepare(
        &mut self,
        frame: CameraFrame<'_>,
    ) -> Result<Letterbox> {
        let side = self.side;
        let scale = side as f32 / frame.width.max(frame.height) as f32;
        let scaled = |len: usize| -> Result<usize> {
            Ok((len as f32 * scale)
                .round()
                .to_usize()
                .context("invalid projection extent")?
                .clamp(1, side))
        };
        let width = scaled(frame.width)?;
        let height = scaled(frame.height)?;
        let left = (side - width) / 2;
        let top = (side - height) / 2;
        let direct = (width, height) == (frame.width, frame.height);
        if self.shape != (frame.width, frame.height) {
            if !direct {
                self.x.set(frame.width, width)?;
                self.y.set(frame.height, height)?;
            }
            self.shape = (frame.width, frame.height);
            self.planes.fill(114.0 / 255.0);
            tracing::debug!(
                width = frame.width,
                height = frame.height,
                side,
                "camera projection configured"
            );
        }
        let line = self
            .line
            .get_mut(..frame.width)
            .context("scanline overflow")?;
        let (red, rest) = self.planes.split_at_mut(side * side);
        let (green, blue) = rest.split_at_mut(side * side);
        let (first, last) = match frame.order {
            PixelOrder::Rgb => (red, blue),
            PixelOrder::Bgr => (blue, red),
        };
        let rows = first
            .chunks_exact_mut(side)
            .zip(green.chunks_exact_mut(side))
            .zip(last.chunks_exact_mut(side));
        for (y, ((a, b), c)) in rows.skip(top).take(height).enumerate() {
            let out = a.iter_mut().zip(b).zip(c).skip(left).take(width);
            if direct {
                for (((a, b), c), pixel) in out.zip(frame.row(y)?) {
                    (*a, *b, *c) = normalized(*pixel);
                }
            } else {
                self.y.accumulate(frame, y, line)?;
                for (x, ((a, b), c)) in out.enumerate() {
                    (*a, *b, *c) = normalized(self.x.sample(x, line)?);
                }
            }
        }
        Ok(Letterbox {
            width: frame.width as f32,
            height: frame.height as f32,
            left: left as f32,
            top: top as f32,
            scale,
        })
    }
}

fn normalized([a, b, c]: [u8; 3]) -> (f32, f32, f32) {
    (
        f32::from(a) / 255.0,
        f32::from(b) / 255.0,
        f32::from(c) / 255.0,
    )
}

impl Axis {
    fn accumulate(
        &self,
        frame: CameraFrame<'_>,
        y: usize,
        line: &mut [[f32; 3]],
    ) -> Result<()> {
        let (start, weights) = self.taps(y)?;
        line.fill([0.0; 3]);
        for (index, &weight) in weights.iter().enumerate() {
            if weight == 0.0 {
                continue;
            }
            let row = frame.row(start + index)?;
            for ([a, b, c], &[r, g, bv]) in line.iter_mut().zip(row) {
                *a += f32::from(r) * weight;
                *b += f32::from(g) * weight;
                *c += f32::from(bv) * weight;
            }
        }
        Ok(())
    }

    fn sample(&self, x: usize, line: &[[f32; 3]]) -> Result<[u8; 3]> {
        let (start, weights) = self.taps(x)?;
        let samples = line
            .get(start..start + weights.len())
            .context("kernel outside scanline")?;
        let mut sum = [0.0; 3];
        for (pixel, &weight) in samples.iter().zip(weights) {
            for (dst, src) in sum.iter_mut().zip(pixel) {
                *dst += src * weight;
            }
        }
        let [Some(r), Some(g), Some(b)] =
            sum.map(|value| value.round().to_u8())
        else {
            eyre::bail!("filter produced a channel outside the byte range")
        };
        Ok([r, g, b])
    }
}
