use std::sync::{Arc, LazyLock};
use std::time::Instant;

use dora_node_api::arrow_v59::array::{
    Array, Float32Array, ListArray, StructArray, UInt8Array, UInt32Array,
    UInt64Array,
};
use dora_node_api::arrow_v59::datatypes::{DataType, Field, Fields};
use dora_node_api::{
    self, DoraNode, Event, MetadataParameters, Parameter,
    dora_core::config::DataId,
};
use galadril_telemetry::{ConfigureTelemetry, TelemetryConfig};
use ringil_core::{Obstacle, ObstacleContract};
use ringil_dora::{
    Provenance,
    telemetry::{DoraTrace, with_telemetry},
};
use ringil_perception::{CameraFrame, MAX_DETECTIONS, PixelOrder};

use ringil_perception::events::InstinctEvent;
use ringil_perception::pipeline::InstinctPipeline;

fn main() -> anyhow::Result<()> {
    with_telemetry("ringil-perception", |_| run())
}

fn run() -> anyhow::Result<()> {
    let contract = ObstacleContract::load()?;
    let provenance =
        Provenance::new(contract.owner(), contract.source_hash())?;
    let telemetry = TelemetryConfig::Library {
        name: "ringil.perception",
        version: env!("CARGO_PKG_VERSION"),
    }
    .configure()?;
    let meter = telemetry.meter();
    let traces = DoraTrace::new(meter);
    let rejected = meter.u64_counter("ringil.perception.rejected").build();
    let duration = meter
        .f64_histogram("ringil.perception.duration")
        .with_unit("s")
        .build();
    let published = meter.u64_counter("ringil.perception.obstacles").build();
    let mut pipeline = InstinctPipeline::new().map_err(inference_error)?;
    let output = DataId::from("obstacles");
    // Up to one obstacle, one person event and one previous loss per admitted row.
    let mut observations = Vec::with_capacity(3 * MAX_DETECTIONS);
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    tracing::info!(source_sha256 = contract.source_hash(), "perception ready");

    while let Some(event) = events.recv() {
        let (input, array) = match event {
            Event::Input { id, metadata, data } if id.as_str() == "image" => {
                (metadata, data.into_inner())
            },
            Event::Stop(_) => break,
            Event::Error(_) | Event::NodeFailed { .. } => {
                anyhow::bail!("Dora input failed")
            },
            _ => continue,
        };
        let span = traces.enter(
            &input.parameters,
            || tracing::info_span!(parent: None, "ringil.perception.frame"),
        );
        let start = Instant::now();
        let frame = camera_time(&input.parameters)
            .and_then(|time| Ok((time, decode_ros2_image(&array)?)));
        let (time, image) = match frame {
            Ok(frame) => frame,
            Err(error) => {
                rejected.add(1, &[]);
                tracing::warn!(%error, "camera frame rejected");
                continue;
            },
        };
        pipeline
            .process_camera(image, &mut observations)
            .map_err(inference_error)?;
        let result = encode_obstacles_to_arrow(&contract, &observations);
        duration.record(start.elapsed().as_secs_f64(), &[]);
        match result {
            Ok(Some(batch)) => {
                let count = u64::try_from(batch.len())?;
                node.send_output(
                    output.clone(),
                    obstacle_metadata(&provenance, &span, time),
                    batch,
                )?;
                published.add(count, &[]);
            },
            Ok(None) => {},
            Err(error) => {
                rejected.add(1, &[]);
                tracing::warn!(%error, "obstacle batch rejected");
            },
        }
    }
    Ok(())
}

fn inference_error(error: eyre::Report) -> anyhow::Error {
    anyhow::Error::from_boxed(error.into())
}

fn camera_time(input: &MetadataParameters) -> anyhow::Result<Option<i64>> {
    match input.get("timestamp_ns") {
        None => Ok(None),
        Some(Parameter::Integer(value)) if *value > 0 => Ok(Some(*value)),
        Some(_) => anyhow::bail!("invalid camera timestamp"),
    }
}

fn obstacle_metadata(
    provenance: &Provenance,
    span: &tracing::Span,
    time: Option<i64>,
) -> MetadataParameters {
    let mut metadata = provenance.metadata(span);
    if let Some(stamp) = time {
        metadata.insert("timestamp_ns".into(), Parameter::Integer(stamp));
    }
    metadata
}

fn column<'a, T: Array + 'static>(
    row: &'a StructArray,
    name: &str,
) -> anyhow::Result<&'a T> {
    row.column_by_name(name)
        .and_then(|array| array.as_any().downcast_ref::<T>())
        .filter(|array| array.len() == 1 && array.is_valid(0))
        .ok_or_else(|| anyhow::anyhow!("invalid Image.{name}"))
}

/// Keep the Arrow owner alive until inference completes. A sliced List may
/// share its child buffer with unrelated rows and nulls outside the frame.
fn decode_ros2_image(
    data: &Arc<dyn Array>,
) -> anyhow::Result<CameraFrame<'_>> {
    let row = data
        .as_any()
        .downcast_ref::<StructArray>()
        .filter(|array| array.len() == 1 && array.is_valid(0))
        .ok_or_else(|| anyhow::anyhow!("expected one Image"))?;
    let width = column::<UInt32Array>(row, "width")?.value(0);
    let height = column::<UInt32Array>(row, "height")?.value(0);
    let step = column::<UInt32Array>(row, "step")?.value(0);
    let encoding = column::<dora_node_api::arrow_v59::array::StringArray>(
        row, "encoding",
    )?
    .value(0);
    let order = match encoding {
        "rgb8" => PixelOrder::Rgb,
        "bgr8" => PixelOrder::Bgr,
        _ => anyhow::bail!("unsupported Image encoding"),
    };
    let list = column::<ListArray>(row, "data")?;
    let [start, end] = list.value_offsets() else {
        anyhow::bail!("invalid image offsets")
    };
    let (start, end) = (usize::try_from(*start)?, usize::try_from(*end)?);
    let raw = list
        .values()
        .as_any()
        .downcast_ref::<UInt8Array>()
        .ok_or_else(|| anyhow::anyhow!("expected bytes"))?;
    let bytes = raw
        .values()
        .get(start..end)
        .ok_or_else(|| anyhow::anyhow!("invalid image range"))?;
    let frame = CameraFrame::new(width, height, step, order, bytes)
        .map_err(inference_error)?;
    if let Some(nulls) = raw.nulls() {
        anyhow::ensure!(
            nulls.slice(start, bytes.len()).null_count() == 0,
            "null camera pixel"
        );
    }
    Ok(frame)
}

/// Only a complete, validated observation batch can leave the tracker.
fn encode_obstacles_to_arrow(
    contract: &ObstacleContract,
    events: &[InstinctEvent],
) -> anyhow::Result<Option<StructArray>> {
    let count = events
        .iter()
        .filter(|e| matches!(e, InstinctEvent::ObstacleDetected { .. }))
        .count();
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
mod tests {
    use super::*;
    use dora_node_api::arrow_v59::array::StringArray;
    use dora_node_api::arrow_v59::datatypes::UInt8Type;

    fn image(
        encoding: &str,
        step: u32,
        bytes: Vec<Option<u8>>,
    ) -> Arc<dyn Array> {
        let pixels = ListArray::from_iter_primitive::<UInt8Type, _, _>([
            Some(vec![None, Some(99)]),
            Some(bytes),
            Some(vec![None]),
        ])
        .slice(1, 1);
        Arc::new(StructArray::from(vec![
            (
                Arc::new(Field::new("height", DataType::UInt32, false)),
                Arc::new(UInt32Array::from(vec![1])) as Arc<dyn Array>,
            ),
            (
                Arc::new(Field::new("width", DataType::UInt32, false)),
                Arc::new(UInt32Array::from(vec![1])),
            ),
            (
                Arc::new(Field::new("encoding", DataType::Utf8, false)),
                Arc::new(StringArray::from(vec![encoding])),
            ),
            (
                Arc::new(Field::new("step", DataType::UInt32, false)),
                Arc::new(UInt32Array::from(vec![step])),
            ),
            (
                Arc::new(Field::new(
                    "data",
                    pixels.data_type().clone(),
                    false,
                )),
                Arc::new(pixels),
            ),
        ]))
    }

    #[test]
    fn checks_ros_layout_before_allocating() -> anyhow::Result<()> {
        let bytes = vec![Some(3), Some(2), Some(1)];
        assert!(decode_ros2_image(&image("mono8", 3, bytes.clone())).is_err());
        assert!(decode_ros2_image(&image("rgb8", 4, bytes.clone())).is_err());
        assert!(decode_ros2_image(&image("rgb8", 3, vec![None; 3])).is_err());
        let frame =
            image("bgr8", 4, vec![Some(3), Some(2), Some(1), Some(42)]);
        let row = frame
            .as_any()
            .downcast_ref::<StructArray>()
            .ok_or_else(|| anyhow::anyhow!("bad struct"))?;
        let data = column::<ListArray>(row, "data")?.value(0);
        let raw = data
            .as_any()
            .downcast_ref::<UInt8Array>()
            .ok_or_else(|| anyhow::anyhow!("bad data"))?;
        let view = decode_ros2_image(&frame)?;
        assert_eq!(view.as_bytes().as_ptr(), raw.values().as_ptr());
        assert_eq!(view.as_bytes(), &[3, 2, 1, 42]);
        assert!(decode_ros2_image(&frame.slice(0, 0)).is_err());
        Ok(())
    }
}

#[cfg(all(test, feature = "onnx-tests"))]
#[test]
fn dora_keeps_the_track_across_two_images() -> anyhow::Result<()> {
    use dora_node_api::integration_testing::{
        IntegrationTestInput, TestingInput, TestingOptions, TestingOutput,
        drain_outputs,
        integration_testing_format::{
            IncomingEvent, InputData, TimedIncomingEvent,
        },
        output_channel, setup_integration_testing,
    };
    use dora_node_api::serde_json::json;
    let field = |name: &str, ty| {
        json!({"name":name, "data_type":ty,
        "nullable":false,"metadata":{},"dict_id":0,"dict_is_ordered":false})
    };
    let schema = json!({"Struct":[
        field("width",json!("UInt32")), field("height",json!("UInt32")),
        field("step",json!("UInt32")),field("encoding",json!("Utf8")),
        field("data",json!({"List":field("item",json!("UInt8"))})),
    ]});
    let frame = |time, stamp, encoding| {
        let mut pixels = vec![0u8; 64 * 193];
        *pixels
            .get_mut(63 * 193 + 2)
            .ok_or_else(|| anyhow::anyhow!("missing test pixel"))? = 255;
        Ok::<_, anyhow::Error>(TimedIncomingEvent {
            time_offset_secs: time,
            event: IncomingEvent::Input {
                id: "image".into(),
                metadata: Some(
                    [("timestamp_ns".to_owned(), Parameter::Integer(stamp))]
                        .into_iter()
                        .collect(),
                ),
                data: Some(Box::new(InputData::JsonObject {
                    data: json!([{"width":64,"height":64,"step":193,"encoding":encoding,"data":pixels}]),
                    data_type: Some(schema.clone()),
                })),
            },
        })
    };
    let mut input = IntegrationTestInput::new(
        "perception".parse()?,
        vec![
            frame(0.01, 42, "bgr8")?,
            frame(0.08, -1, "rgb8")?,
            frame(0.15, 43, "rgb8")?,
        ],
    );
    input.outputs.insert("obstacles".into());
    let (tx, mut rx) = output_channel();
    setup_integration_testing(
        TestingInput::Input(input),
        TestingOutput::ToChannel(tx),
        TestingOptions::default(),
    );
    main()?;
    let outputs = drain_outputs(&mut rx);
    assert_eq!(outputs.len(), 2);
    for (row, confidence) in outputs.iter().zip([0.75, 0.5625]) {
        let obstacle = row
            .get("data")
            .and_then(|v| v.get(0))
            .ok_or_else(|| anyhow::anyhow!("no obstacle"))?;
        assert_eq!(obstacle.get("confidence"), Some(&json!(confidence)));
        assert_eq!(obstacle.get("class"), Some(&json!(0)));
        assert_eq!(obstacle.get("width"), Some(&json!(48.0)));
        assert_eq!(obstacle.get("id"), Some(&json!(1)));
    }
    Ok(())
}

#[test]
fn obstacle_publication_is_atomic_and_excludes_identity_data()
-> anyhow::Result<()> {
    use ringil_perception::{ObjectClass, OrientedBoundingBox};
    let contract = ringil_core::ObstacleContract::load()?;
    let detection = |confidence| InstinctEvent::ObstacleDetected {
        id: 1,
        class: ObjectClass::Car,
        obb: OrientedBoundingBox {
            cx: 10.0,
            cy: 10.0,
            width: 5.0,
            height: 7.0,
            angle: 0.0,
        },
        confidence,
    };
    let identity = InstinctEvent::PersonIdentityExtracted {
        track_id: 1,
        embedding: vec![0.5; 512],
    };
    assert!(
        encode_obstacles_to_arrow(
            &contract,
            &[detection(0.9), detection(f32::NAN)]
        )
        .is_err()
    );
    assert!(
        encode_obstacles_to_arrow(&contract, std::slice::from_ref(&identity))?
            .is_none()
    );
    let batch =
        encode_obstacles_to_arrow(&contract, &[detection(0.9), identity])?
            .ok_or_else(|| anyhow::anyhow!("valid observation missing"))?;
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch.column_names(),
        ["id", "class", "cx", "cy", "width", "height", "confidence"]
    );
    Ok(())
}

#[test]
fn camera_cannot_replace_the_output_contract_or_forward_private_metadata()
-> anyhow::Result<()> {
    use dora_node_api::{Parameter, get_integer_param, get_string_param};
    let contract = ringil_core::ObstacleContract::load()?;
    let provenance = ringil_dora::Provenance::new(
        contract.owner(),
        contract.source_hash(),
    )?;
    let mut input = dora_node_api::MetadataParameters::default();
    let span = tracing::Span::none();
    assert_eq!(
        obstacle_metadata(&provenance, &span, camera_time(&input)?).len(),
        2
    );
    for key in [
        "source_sha256",
        "gol_owner",
        "private",
        "open_telemetry_context",
    ] {
        input.insert(key.into(), Parameter::String("forged".into()));
    }
    input.insert("timestamp_ns".into(), Parameter::Integer(42));
    let output = obstacle_metadata(&provenance, &span, camera_time(&input)?);
    assert_eq!(output.len(), 3);
    assert_eq!(get_integer_param(&output, "timestamp_ns"), Some(42));
    assert_eq!(
        get_string_param(&output, "source_sha256"),
        Some(contract.source_hash())
    );
    assert!(get_string_param(&output, "gol_owner").is_some_and(|s| {
        s.contains("ringil.perception") && s.contains("Obstacle")
    }));
    for bad in [
        Parameter::Integer(0),
        Parameter::Integer(-1),
        Parameter::String("42".into()),
    ] {
        input.insert("timestamp_ns".into(), bad);
        assert!(camera_time(&input).is_err());
    }
    Ok(())
}
