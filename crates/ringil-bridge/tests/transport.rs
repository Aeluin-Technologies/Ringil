//! Exercise subscription lifetime, saturation and loss on an isolated Zenoh
//! session.

use std::time::Duration;

use anyhow::Result;
use dora_node_api::integration_testing::integration_testing_format::{
    IncomingEvent, TimedIncomingEvent,
};
use dora_node_api::integration_testing::{
    IntegrationTestInput, TestingInput, TestingOptions, TestingOutput,
    drain_outputs, output_channel, setup_integration_testing,
};
use dora_ros2_bridge::transport::Ros2Qos;
use dora_ros2_bridge::transport::zenoh::compatibility::TypeDescriptionResolver;
use dora_ros2_bridge::transport::zenoh::keyexpr::TopicToken;
use dora_ros2_bridge::transport::zenoh::pubsub::NodePublisher;
use dora_ros2_bridge::transport::zenoh::qos::ZenohQosMapping;
use dora_ros2_bridge::transport::zenoh::{
    Context, ContextOptions, serialize_cdr,
};
use ringil_bridge::ros::TemperatureTopic;
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ros_cdr_over_zenoh_reaches_dora_and_recovers_after_disconnect()
-> Result<()> {
    let context = Context::open(ContextOptions {
        domain_id: 42,
        config_uri: Some(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/isolated.json5"
            )
            .into(),
        ),
    })
    .await?;
    let node = context
        .create_node(&context.zid(), "1", "/", "/ringil", "test")
        .await?;
    assert!(
        TemperatureTopic::new(42, &TypeDescriptionResolver::default())
            .is_err()
    );
    let incompatible =
        TypeDescriptionResolver::from_prefixes([std::path::Path::new(env!(
            "CARGO_MANIFEST_DIR"
        ))
        .join("tests/fixtures/wrong")]);
    assert!(TemperatureTopic::new(42, &incompatible).is_err());
    let resolver =
        TypeDescriptionResolver::from_prefixes([std::path::Path::new(env!(
            "CARGO_MANIFEST_DIR"
        ))
        .join("tests/fixtures")]);
    let topic = TemperatureTopic::new(42, &resolver)?;
    let sub = topic.subscribe(&node).await?;
    // The test peer must use the Lyrical wire identity independently of
    // the subscriber's resolver, so an incorrect data key cannot self-match.
    let start_publisher = || async {
        let hash = "RIHS01_705ba9c3d1a09df43737eb67095534de36fd426c0587779bda2bc51fe790182a";
        let name = "std_msgs::msg::dds_::Float64_";
        let qos = Ros2Qos::default();
        NodePublisher::declare(
            &node,
            &format!("42/ringil/temperature_celsius/{name}/{hash}"),
            TopicToken {
                name: "/ringil/temperature_celsius".into(),
                type_name: name.into(),
                type_hash: hash.into(),
                qos: ZenohQosMapping::from_ros_qos(&qos).to_string(),
            },
            &qos,
        )
        .await
    };
    let publisher = start_publisher().await?;
    publisher.publish_at(&[0; 4], 1).await?;
    for seq in 1..=64 {
        publisher
            .publish_at(&serialize_cdr(&(seq as f64,))?, seq)
            .await?;
    }
    timeout(Duration::from_secs(3), async {
        while sub.stats().dropped_samples < 63 {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(sub.stats().malformed_samples, 1);
    let reading = sub
        .latest()?
        .ok_or_else(|| anyhow::anyhow!("lost latest sample"))?;
    assert_eq!(reading.timestamp_ns(), 64);
    assert_eq!(reading.millicelsius(), 64000);
    publisher
        .publish_at(&serialize_cdr(&(80.0_f64,))?, 500)
        .await?;
    publisher
        .publish_at(&serialize_cdr(&(81.0_f64,))?, 501)
        .await?;
    timeout(Duration::from_secs(3), async {
        while sub.stats().dropped_samples < 64 {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    drop(publisher);
    tokio::time::sleep(Duration::from_millis(260)).await;
    let stale = sub
        .latest()?
        .ok_or_else(|| anyhow::anyhow!("lost queued sample"))?;
    assert!(stale.queue_age_ns() > 250_000_000);
    assert!(
        timeout(Duration::from_millis(30), async {
            loop {
                match sub.latest() {
                    Ok(None) => {
                        tokio::time::sleep(Duration::from_millis(1)).await
                    },
                    other => break other,
                }
            }
        })
        .await
        .is_err()
    );
    let publisher = start_publisher().await?;
    publisher
        .publish_at(&serialize_cdr(&(12.0_f64,))?, 65)
        .await?;
    let mut rx = tokio::task::spawn_blocking(move || -> Result<_> {
        let tick = |time_offset_secs| TimedIncomingEvent {
            time_offset_secs,
            event: IncomingEvent::Input {
                id: "tick".into(),
                metadata: None,
                data: None,
            },
        };
        let mut inputs = IntegrationTestInput::new(
            "analysis".parse()?,
            vec![tick(0.01), tick(0.02)],
        );
        inputs.outputs.insert("thermal_state".into());
        let (tx, rx) = output_channel();
        setup_integration_testing(
            TestingInput::Input(inputs),
            TestingOutput::ToChannel(tx),
            TestingOptions::default(),
        );
        let mut queued = Some(stale);
        ringil_bridge::dora::run(ringil_bridge::dora::Inputs::Thermal(
            &mut || match queued.take() {
                Some(sample) => Ok(Some(sample)),
                None => sub.latest(),
            },
        ))?;
        Ok(rx)
    })
    .await??;
    let outputs = drain_outputs(&mut rx);
    assert_eq!(outputs.len(), 1);
    let output = outputs
        .first()
        .ok_or_else(|| anyhow::anyhow!("no Dora output"))?;
    assert_eq!(
        output.get("id"),
        Some(&dora_node_api::serde_json::json!("thermal_state"))
    );
    assert_eq!(
        output.get("data"),
        Some(&dora_node_api::serde_json::json!(["Nominal"]))
    );
    Ok(())
}
