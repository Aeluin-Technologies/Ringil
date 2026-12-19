//! ONNX adapter for end-to-end YOLO26 COCO exports.

mod input;
use std::path::Path;

use eyre::{ContextCompat, Result, ensure};
use input::ModelInput;
use num_traits::ToPrimitive;
use ort::session::Session;
use ort::value::{TensorElementType, TensorRef};

use crate::CameraFrame;
use crate::events::{ObjectClass, OrientedBoundingBox};

pub struct YoloDetector {
    model: Session,
    side: u32,
    input: ModelInput,
}

impl YoloDetector {
    pub fn new(model_path: impl AsRef<Path>) -> Result<Self> {
        let model = super::session(model_path.as_ref())?;
        let ([input], [output]) = (model.inputs(), model.outputs()) else {
            eyre::bail!("expected a single image and one detection tensor")
        };
        let [1, 3, h, w] = **input
            .dtype()
            .tensor_shape()
            .context("missing input shape")?
        else {
            eyre::bail!("expected NCHW RGB")
        };
        ensure!(w == h && (1..=2048).contains(&w), "invalid image size");
        let side = u32::try_from(w)?;
        let max_rows = i64::try_from(crate::MAX_DETECTIONS)?;
        ensure!(
            input.dtype().tensor_type() == Some(TensorElementType::Float32) &&
                output.dtype().tensor_type() ==
                    Some(TensorElementType::Float32) &&
                matches!(
                    **output
                        .dtype()
                        .tensor_shape()
                        .context("missing output shape")?,
                    [1, rows, 6] if (1..=max_rows).contains(&rows)
                ),
            "expected fixed FP32 end-to-end output"
        );
        Ok(Self {
            model,
            side,
            input: ModelInput::new(side),
        })
    }

    pub(crate) fn detect_frame(
        &mut self,
        frame: CameraFrame<'_>,
        mut accept: impl FnMut(OrientedBoundingBox, f32, ObjectClass),
    ) -> Result<()> {
        let layout = self.input.prepare(frame)?;
        let side = self.side as usize;
        let input = TensorRef::from_array_view((
            [1, 3, side, side],
            self.input.planes.as_slice(),
        ))?;
        let outputs = self.model.run(ort::inputs![input])?;
        let output = outputs.values().next().context("missing detections")?;
        let (_, data) = output.try_extract_tensor::<f32>()?;
        for row in data.as_chunks::<6>().0 {
            if let Some((bbox, score, class)) = layout.project(*row)? {
                accept(bbox, score, class);
            }
        }
        Ok(())
    }
}

struct Letterbox {
    width: f32,
    height: f32,
    left: f32,
    top: f32,
    scale: f32,
}

impl Letterbox {
    fn project(
        &self,
        row: [f32; 6],
    ) -> Result<Option<(OrientedBoundingBox, f32, ObjectClass)>> {
        let [x1, y1, x2, y2, score, class] = row;
        ensure!(
            row.iter().all(|v| v.is_finite()) && (0.0..=1.0).contains(&score),
            "invalid detection"
        );
        if score < 0.1 {
            return Ok(None);
        }
        ensure!(
            class.fract() == 0.0 && (0.0..80.0).contains(&class),
            "invalid COCO class"
        );
        let [left, right] = [x1, x2]
            .map(|x| ((x - self.left) / self.scale).clamp(0.0, self.width));
        let [top, bottom] = [y1, y2]
            .map(|y| ((y - self.top) / self.scale).clamp(0.0, self.height));
        if right <= left || bottom <= top {
            return Ok(None);
        }
        let bbox = OrientedBoundingBox {
            cx: (left + right) * 0.5,
            cy: (top + bottom) * 0.5,
            width: right - left,
            height: bottom - top,
            angle: 0.0,
        };
        let code = class.to_u8().context("unrepresentable COCO index")?;
        Ok(Some((bbox, score, coco_class(code))))
    }
}

/// COCO labels and the stable Ringil wire enum use distinct numbering.
fn coco_class(id: u8) -> ObjectClass {
    match id {
        0..=3 | 6 => ObjectClass::from(i64::from(id)),
        5 => ObjectClass::Bus,
        7 => ObjectClass::Truck,
        9..=13 => ObjectClass::from(i64::from(id) + 1),
        14..=23 => ObjectClass::Animal,
        24..=26 => ObjectClass::from(i64::from(id) + 6),
        28 => ObjectClass::Suitcase,
        _ => ObjectClass::Unknown,
    }
}
#[test]
fn coco_indices_are_not_ringil_wire_ids() {
    assert_eq!(coco_class(4), ObjectClass::Unknown);
    assert_eq!(coco_class(5), ObjectClass::Bus);
    assert_eq!(coco_class(7), ObjectClass::Truck);
    assert_eq!(coco_class(16), ObjectClass::Animal);
    assert_eq!(coco_class(24), ObjectClass::Backpack);
}

#[cfg(all(test, feature = "onnx-tests"))]
#[test]
fn letterbox_coordinates_and_invalid_graphs() -> Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("MODEL_DIR")?);
    let mut detector = YoloDetector::new(dir.join("yolo26s.onnx"))?;
    let image = image::RgbImage::new(128, 64);
    let frame = CameraFrame::rgb(&image)?;
    let mut detections = Vec::new();
    detector.detect_frame(frame, |bbox, _, _| detections.push(bbox))?;
    let [b] = detections.as_slice() else {
        eyre::bail!("expected exactly one box")
    };
    assert_eq!(b.to_tlwh(), [16.0, 0.0, 96.0, 64.0]);
    assert!(YoloDetector::new(dir.join("buffalo_s/det_10g.onnx")).is_err());
    let mut invalid = YoloDetector::new(dir.join("invalid.onnx"))?;
    assert!(
        invalid
            .detect_frame(frame, |bbox, _, _| detections.push(bbox))
            .is_err()
    );
    assert_eq!(detections.len(), 1);
    Ok(())
}

#[cfg(test)]
mod pixel_tests;
