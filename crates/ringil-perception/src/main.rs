use std::sync::Arc;

use dora_node_api::arrow_v59::array::{
    Array, Float32Array, ListArray, StructArray, UInt8Array, UInt32Array,
    UInt64Array,
};
use dora_node_api::arrow_v59::datatypes::{DataType, Field};
use dora_node_api::{self, DoraNode, Event, dora_core::config::DataId};
use image::{DynamicImage, RgbImage};

use ringil_perception::events::InstinctEvent;
use ringil_perception::pipeline::InstinctPipeline;

fn main() -> eyre::Result<()> {
    let (mut node, mut events) = DoraNode::init_from_env_force()?;
    let mut pipeline = InstinctPipeline::new()?;

    let output_obstacles = DataId::from("obstacles");

    tracing::info!("ringil perception node started");

    while let Some(event) = events.recv() {
        match event {
            Event::Input { id, metadata, data } => {
                if id.as_str() == "image" {
                    let array = data.into_inner();

                    let image = match decode_ros2_image(&array) {
                        Ok(img) => img,
                        Err(err) => {
                            tracing::error!(
                                ?err,
                                "failed to decode image from ros2"
                            );
                            continue;
                        },
                    };

                    let instinct_events = pipeline.process_frame(image)?;
                    if let Some(arrow_obstacles) =
                        encode_obstacles_to_arrow(&instinct_events)
                    {
                        node.send_output(
                            output_obstacles.clone(),
                            metadata.parameters,
                            arrow_obstacles,
                        )?;
                    }
                }
            },
            Event::Stop(_) => {
                tracing::info!("received stop signal, shutting down");
                break;
            },
            Event::Error(_) | Event::NodeFailed { .. } => {
                eyre::bail!("Dora input failed")
            },
            _ => {},
        }
    }

    Ok(())
}

fn column<'a, T: Array + 'static>(
    row: &'a StructArray,
    name: &str,
) -> eyre::Result<&'a T> {
    row.column_by_name(name)
        .and_then(|array| array.as_any().downcast_ref::<T>())
        .filter(|array| array.len() == 1 && array.is_valid(0))
        .ok_or_else(|| eyre::eyre!("invalid Image.{name}"))
}

/// One owned RGB buffer is required by the inference API. Validate the entire
/// layout first so padding or a malformed list cannot shift pixel boundaries.
fn decode_ros2_image(data: &Arc<dyn Array>) -> eyre::Result<DynamicImage> {
    let row = data
        .as_any()
        .downcast_ref::<StructArray>()
        .filter(|array| array.len() == 1 && array.is_valid(0))
        .ok_or_else(|| eyre::eyre!("expected one Image"))?;
    let width = column::<UInt32Array>(row, "width")?.value(0);
    let height = column::<UInt32Array>(row, "height")?.value(0);
    let step = column::<UInt32Array>(row, "step")?.value(0);
    let encoding = column::<dora_node_api::arrow_v59::array::StringArray>(
        row, "encoding",
    )?
    .value(0);
    eyre::ensure!(
        matches!(encoding, "rgb8" | "bgr8"),
        "unsupported Image encoding"
    );
    eyre::ensure!(
        (1..=8192).contains(&width)
            && (1..=8192).contains(&height)
            && step >= width * 3,
        "invalid dimensions or stride"
    );
    let list = column::<ListArray>(row, "data")?.value(0);
    let raw = list
        .as_any()
        .downcast_ref::<UInt8Array>()
        .ok_or_else(|| eyre::eyre!("expected bytes"))?;
    let size = u64::from(step) * u64::from(height);
    eyre::ensure!(
        size <= 32 * 1024 * 1024
            && raw.len() == usize::try_from(size)?
            && raw.null_count() == 0,
        "invalid image payload"
    );
    let row_bytes = usize::try_from(width * 3)?;
    let mut pixels = Vec::with_capacity(row_bytes * usize::try_from(height)?);
    for line in raw.values().chunks_exact(usize::try_from(step)?) {
        pixels.extend_from_slice(
            line.get(..row_bytes)
                .ok_or_else(|| eyre::eyre!("short scanline"))?,
        );
    }
    if encoding == "bgr8" {
        for [blue, _, red] in pixels.as_chunks_mut::<3>().0 {
            std::mem::swap(blue, red);
        }
    }
    RgbImage::from_raw(width, height, pixels)
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| eyre::eyre!("invalid RGB dimensions"))
}

/// Encodes a list of `ObstacleDetected` events into an Apache Arrow `StructArray`
fn encode_obstacles_to_arrow(events: &[InstinctEvent]) -> Option<StructArray> {
    let mut ids = Vec::new();
    let mut classes = Vec::new();
    let mut cxs = Vec::new();
    let mut cys = Vec::new();
    let mut widths = Vec::new();
    let mut heights = Vec::new();
    let mut confs = Vec::new();

    for event in events {
        if let InstinctEvent::ObstacleDetected {
            id,
            class,
            obb,
            confidence,
        } = event
        {
            ids.push(*id);
            classes.push(*class as u8);
            cxs.push(obb.cx);
            cys.push(obb.cy);
            widths.push(obb.width);
            heights.push(obb.height);
            confs.push(*confidence);
        }
    }

    if ids.is_empty() {
        return None;
    }

    let fields = vec![
        Arc::new(Field::new("id", DataType::UInt64, false)),
        Arc::new(Field::new("class", DataType::UInt8, false)),
        Arc::new(Field::new("cx", DataType::Float32, false)),
        Arc::new(Field::new("cy", DataType::Float32, false)),
        Arc::new(Field::new("width", DataType::Float32, false)),
        Arc::new(Field::new("height", DataType::Float32, false)),
        Arc::new(Field::new("confidence", DataType::Float32, false)),
    ];

    let arrays: Vec<Arc<dyn Array>> = vec![
        Arc::new(UInt64Array::from(ids)),
        Arc::new(UInt8Array::from(classes)),
        Arc::new(Float32Array::from(cxs)),
        Arc::new(Float32Array::from(cys)),
        Arc::new(Float32Array::from(widths)),
        Arc::new(Float32Array::from(heights)),
        Arc::new(Float32Array::from(confs)),
    ];

    StructArray::try_new(fields.into(), arrays, None)
        .map_err(|err| {
            tracing::error!(?err, "failed to construct arrow StructArray")
        })
        .ok()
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
        let pixels =
            ListArray::from_iter_primitive::<UInt8Type, _, _>([Some(bytes)]);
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
    fn checks_ros_layout_before_allocating() -> eyre::Result<()> {
        let bytes = vec![Some(3), Some(2), Some(1)];
        assert!(decode_ros2_image(&image("mono8", 3, bytes.clone())).is_err());
        assert!(decode_ros2_image(&image("rgb8", 4, bytes.clone())).is_err());
        assert!(decode_ros2_image(&image("rgb8", 3, vec![None; 3])).is_err());
        let frame = image("bgr8", 3, bytes);
        assert_eq!(decode_ros2_image(&frame)?.as_bytes(), &[1, 2, 3]);
        assert!(decode_ros2_image(&frame.slice(0, 0)).is_err());
        Ok(())
    }
}

#[cfg(all(test, feature = "onnx-tests"))]
#[test]
fn dora_keeps_the_track_across_two_images() -> eyre::Result<()> {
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
    let frame = |time| TimedIncomingEvent {
        time_offset_secs: time,
        event: IncomingEvent::Input {
            id: "image".into(),
            metadata: None,
            data: Some(Box::new(InputData::JsonObject {
                data: json!([{"width":64,"height":64,"step":192,"encoding":"rgb8","data":vec![0u8;64*64*3]}]),
                data_type: Some(schema.clone()),
            })),
        },
    };
    let mut input = IntegrationTestInput::new(
        "perception".parse()?,
        vec![frame(0.01), frame(0.15)],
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
    for row in &outputs {
        let obstacle = row
            .get("data")
            .and_then(|v| v.get(0))
            .ok_or_else(|| eyre::eyre!("no obstacle"))?;
        assert_eq!(obstacle.get("class"), Some(&json!(0)));
        assert_eq!(obstacle.get("width"), Some(&json!(48.0)));
        assert_eq!(obstacle.get("id"), Some(&json!(1)));
    }
    Ok(())
}
