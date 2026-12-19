//! Select the offline replay or bind receive-only adapters to the Dora loop.

use anyhow::{Context as _, Result};
use dora_ros2_bridge::transport::zenoh::compatibility::TypeDescriptionResolver;
use dora_ros2_bridge::transport::zenoh::{Context, ContextOptions};
use ringil_bridge::dora;
use ringil_bridge::ros::TemperatureTopic;
use ringil_dora::telemetry::with_telemetry;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None, None) => {
            with_telemetry("ringil-bridge", |runtime| run(runtime, false))
        },
        (Some("--combined"), None) => {
            with_telemetry("ringil-bridge", |runtime| run(runtime, true))
        },
        (Some("--imu"), None) => {
            with_telemetry("ringil-bridge", |_| dora::run(dora::Inputs::Imu))
        },
        (Some("--simulate"), None) => {
            println!("{:?}", ringil_core::simulation::measure(300_000)?);
            Ok(())
        },
        _ => anyhow::bail!("expected --simulate, --combined or --imu"),
    }
}

fn run(runtime: &tokio::runtime::Runtime, combined: bool) -> Result<()> {
    let config_uri = std::env::var("ZENOH_SESSION_CONFIG_URI")
        .context("missing Zenoh session policy")?;
    let domain_id = std::env::var("ROS_DOMAIN_ID")?.parse::<u16>()?.into();
    let topic = TemperatureTopic::new(
        domain_id,
        &TypeDescriptionResolver::from_ament_prefix_path(),
    )?;
    let context = runtime.block_on(Context::open(ContextOptions {
        domain_id,
        config_uri: Some(config_uri),
    }))?;
    let node = runtime.block_on(context.create_node(
        &context.zid(),
        "1",
        "/",
        "/ringil",
        "analysis",
    ))?;
    let subscription = runtime.block_on(topic.subscribe(&node))?;
    let mut latest = || subscription.latest();
    dora::run(if combined {
        dora::Inputs::Combined(&mut latest)
    } else {
        dora::Inputs::Thermal(&mut latest)
    })
}
