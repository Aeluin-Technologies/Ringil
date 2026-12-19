//! Arrow output adapter for the validated, non-identifying obstacle stream.

use std::sync::{Arc, LazyLock};

use dora_node_api::arrow_v59::array::{
    Array, Float32Array, StructArray, UInt8Array, UInt64Array,
};
use dora_node_api::arrow_v59::datatypes::{DataType, Field, Fields};
use ringil_core::{Obstacle, ObstacleContract};

use crate::InstinctEvent;

/// Only a complete, validated observation batch can leave the tracker.
/// Non-obstacle events are ignored. An empty selection yields None.
///
/// # Errors
/// Rejects oversized batches, duplicate tracks, rotated boxes, failed
/// GOL facts and invalid Arrow layouts before returning any rows.
pub fn encode_obstacles_to_arrow(
    contract: &ObstacleContract,
    events: &[InstinctEvent],
) -> anyhow::Result<Option<StructArray>> {
    let count = events
        .iter()
        .filter(|e| matches!(e, InstinctEvent::ObstacleDetected { .. }))
        .count();
    anyhow::ensure!(
        count <= crate::MAX_DETECTIONS,
        "obstacle batch exceeds detector budget"
    );
    if count == 0 {
        return Ok(None);
    }
    let mut ids = Vec::with_capacity(count);
    let mut classes = Vec::with_capacity(count);
    let mut cxs = Vec::with_capacity(count);
    let mut cys = Vec::with_capacity(count);
    let mut widths = Vec::with_capacity(count);
    let mut heights = Vec::with_capacity(count);
    let mut confs = Vec::with_capacity(count);

    for event in events {
        if let InstinctEvent::ObstacleDetected {
            id,
            class,
            obb,
            confidence,
        } = event
        {
            anyhow::ensure!(
                obb.angle == 0.0,
                "oriented box cannot be published without angle"
            );
            contract.check(&Obstacle {
                id: *id,
                class: *class,
                cx: obb.cx,
                cy: obb.cy,
                width: obb.width,
                height: obb.height,
                confidence: *confidence,
            })?;
            anyhow::ensure!(
                !ids.contains(id),
                "duplicate track in obstacle batch"
            );
            ids.push(*id);
            classes.push(*class as u8);
            cxs.push(obb.cx);
            cys.push(obb.cy);
            widths.push(obb.width);
            heights.push(obb.height);
            confs.push(*confidence);
        }
    }

    static FIELDS: LazyLock<Fields> = LazyLock::new(|| {
        vec![
            Arc::new(Field::new("id", DataType::UInt64, false)),
            Arc::new(Field::new("class", DataType::UInt8, false)),
            Arc::new(Field::new("cx", DataType::Float32, false)),
            Arc::new(Field::new("cy", DataType::Float32, false)),
            Arc::new(Field::new("width", DataType::Float32, false)),
            Arc::new(Field::new("height", DataType::Float32, false)),
            Arc::new(Field::new("confidence", DataType::Float32, false)),
        ]
        .into()
    });

    let arrays: Vec<Arc<dyn Array>> = vec![
        Arc::new(UInt64Array::from(ids)),
        Arc::new(UInt8Array::from(classes)),
        Arc::new(Float32Array::from(cxs)),
        Arc::new(Float32Array::from(cys)),
        Arc::new(Float32Array::from(widths)),
        Arc::new(Float32Array::from(heights)),
        Arc::new(Float32Array::from(confs)),
    ];

    Ok(Some(StructArray::try_new(FIELDS.clone(), arrays, None)?))
}

#[cfg(test)]
fn detection(id: u64, confidence: f32) -> InstinctEvent {
    InstinctEvent::ObstacleDetected {
        id,
        class: crate::ObjectClass::Car,
        obb: crate::OrientedBoundingBox {
            cx: 10.0,
            cy: 10.0,
            width: 5.0,
            height: 7.0,
            angle: 0.0,
        },
        confidence,
    }
}

#[test]
fn obstacle_publication_is_atomic_and_excludes_identity_data()
-> anyhow::Result<()> {
    let contract = ObstacleContract::load()?;
    let identity = InstinctEvent::PersonIdentityExtracted {
        track_id: 1,
        embedding: vec![0.5; 512],
    };
    assert!(
        encode_obstacles_to_arrow(
            &contract,
            &[detection(1, 0.9), detection(2, f32::NAN)]
        )
        .is_err()
    );
    assert!(
        encode_obstacles_to_arrow(&contract, std::slice::from_ref(&identity))?
            .is_none()
    );
    let batch =
        encode_obstacles_to_arrow(&contract, &[detection(1, 0.9), identity])?
            .ok_or_else(|| anyhow::anyhow!("valid observation missing"))?;
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch.column_names(),
        ["id", "class", "cx", "cy", "width", "height", "confidence"]
    );
    Ok(())
}

#[test]
fn rejects_duplicate_ids_and_out_of_budget_batches_atomically()
-> anyhow::Result<()> {
    let contract = ObstacleContract::load()?;
    let mut batch = (1..=crate::MAX_DETECTIONS as u64)
        .map(|id| detection(id, 0.9))
        .collect::<Vec<_>>();
    assert_eq!(
        encode_obstacles_to_arrow(&contract, &batch)?
            .as_ref()
            .map(Array::len),
        Some(crate::MAX_DETECTIONS)
    );
    batch.push(detection(crate::MAX_DETECTIONS as u64 + 1, 0.9));
    assert!(encode_obstacles_to_arrow(&contract, &batch).is_err());
    assert!(
        encode_obstacles_to_arrow(
            &contract,
            &[detection(1, 0.9), detection(2, 0.7), detection(1, 0.8)]
        )
        .is_err()
    );
    Ok(())
}
