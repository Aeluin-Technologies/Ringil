use super::types::Face;

pub fn decode(
    index: usize,
    stride: usize,
    distances: &[f32],
    points: &[f32],
    score: f32,
) -> eyre::Result<Face> {
    let &[left, top, right, bottom] = distances else {
        eyre::bail!("invalid bounding box")
    };
    eyre::ensure!(
        matches!(stride, 8 | 16 | 32)
            && index < 2 * (640 / stride).pow(2)
            && (0.0..=1.0).contains(&score)
            && points.len() == 10
            && points
                .iter()
                .chain(distances)
                .all(|value| (value * stride as f32).is_finite()),
        "invalid anchor"
    );
    let row = index / 2;
    let cx = (row % (640 / stride) * stride) as f32;
    let cy = (row / (640 / stride) * stride) as f32;
    let scale = stride as f32;
    let mut keypoints = [(0.0, 0.0); 5];
    for (point, [x, y]) in keypoints.iter_mut().zip(points.as_chunks::<2>().0)
    {
        *point = (cx + x * scale, cy + y * scale);
    }
    Ok(Face {
        score,
        bbox: (
            cx - left * scale,
            cy - top * scale,
            cx + right * scale,
            cy + bottom * scale,
        ),
        keypoints,
    })
}

pub fn nms(mut faces: Vec<Face>, iou_threshold: f32) -> Vec<Face> {
    faces.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));

    let mut keep = Vec::with_capacity(faces.len());
    let mut suppressed = vec![false; faces.len()];

    for (i, f1) in faces.iter().enumerate() {
        if suppressed.get(i) == Some(&true) {
            continue;
        }
        keep.push(*f1);

        let area1 =
            (f1.bbox.2 - f1.bbox.0 + 1.0) * (f1.bbox.3 - f1.bbox.1 + 1.0);

        for (f2, skipped) in faces.iter().zip(&mut suppressed).skip(i + 1) {
            if *skipped {
                continue;
            }
            let area2 =
                (f2.bbox.2 - f2.bbox.0 + 1.0) * (f2.bbox.3 - f2.bbox.1 + 1.0);

            // Compute Intersection over Union (IoU)
            let xx1 = f1.bbox.0.max(f2.bbox.0);
            let yy1 = f1.bbox.1.max(f2.bbox.1);
            let xx2 = f1.bbox.2.min(f2.bbox.2);
            let yy2 = f1.bbox.3.min(f2.bbox.3);

            let w = (xx2 - xx1 + 1.0).max(0.0);
            let h = (yy2 - yy1 + 1.0).max(0.0);
            let inter = w * h;
            let iou = inter / (area1 + area2 - inter);

            if iou > iou_threshold {
                *skipped = true;
            }
        }
    }

    keep
}

#[test]
fn rejects_partial_tensor_rows() {
    assert!(decode(0, 8, &[0.0; 3], &[0.0; 10], 0.9).is_err());
    assert!(decode(0, 8, &[0.0; 4], &[0.0; 9], 0.9).is_err());
    assert!(decode(0, 8, &[0.0; 4], &[f32::NAN; 10], 0.9).is_err());
    assert!(decode(0, 8, &[0.0; 4], &[0.0; 10], 0.9).is_ok());
}

#[test]
fn nms_keeps_distinct_faces_and_best_overlapping_score() -> eyre::Result<()> {
    let candidate =
        |index, score| decode(index, 8, &[1.0; 4], &[0.0; 10], score);
    let kept = nms(
        vec![candidate(0, 0.6)?, candidate(1, 0.9)?, candidate(8, 0.7)?],
        0.4,
    );
    assert_eq!(kept.iter().map(|f| f.score).collect::<Vec<_>>(), [0.9, 0.7]);
    assert!(candidate(12800, 0.9).is_err());
    assert!(candidate(0, f32::NAN).is_err());
    assert!(decode(0, 8, &[f32::MAX; 4], &[0.0; 10], 0.8).is_err());
    Ok(())
}
