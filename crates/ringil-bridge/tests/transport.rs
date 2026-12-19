use std::time::Duration;

use anyhow::Result;
use dora_node_api::integration_testing::{
    IntegrationTestInput, TestingInput, TestingOptions, TestingOutput,
    drain_outputs,
    integration_testing_format::{IncomingEvent, TimedIncomingEvent},
    output_channel, setup_integration_testing,
};
use dora_ros2_bridge::{
    transport::zenoh::compatibility::TypeDescriptionResolver,
    transport::zenoh::{Context, ContextOptions, serialize_cdr},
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
    let publisher = topic.publisher(&node).await?;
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
    let reading = topic
        .latest(&sub)?
        .ok_or_else(|| anyhow::anyhow!("lost latest sample"))?;
    assert_eq!(reading.timestamp_ns(), 64);
    assert_eq!(reading.millicelsius(), 64000);
    drop(publisher);
    assert!(
        timeout(Duration::from_millis(30), sub.recv_async())
            .await
            .is_err()
    );
    let publisher = topic.publisher(&node).await?;
    publisher
        .publish_at(&serialize_cdr(&(12.0_f64,))?, 65)
        .await?;
    let mut rx = tokio::task::spawn_blocking(move || -> Result<_> {
        let tick = TimedIncomingEvent {
            time_offset_secs: 0.01,
            event: IncomingEvent::Input {
                id: "tick".into(),
                metadata: None,
                data: None,
            },
        };
        let mut inputs =
            IntegrationTestInput::new("analysis".parse()?, vec![tick]);
        inputs.outputs.insert("thermal_state".into());
        let (tx, rx) = output_channel();
        setup_integration_testing(
            TestingInput::Input(inputs),
            TestingOutput::ToChannel(tx),
            TestingOptions::default(),
        );
        ringil_bridge::dora::run(|| topic.latest(&sub))?;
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
