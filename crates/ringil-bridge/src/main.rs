use anyhow::{Context as _, Result};
use dora_ros2_bridge::{
    transport::zenoh::compatibility::TypeDescriptionResolver,
    transport::zenoh::{Context, ContextOptions},
};
use ringil_bridge::telemetry::with_telemetry;
use ringil_bridge::{dora, ros::TemperatureTopic};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let imu = match (args.next().as_deref(), args.next()) {
        (None, None) => false,
        (Some("--imu"), None) => true,
        (Some("--simulate"), None) => {
            println!("{:?}", ringil_bridge::simulation::measure(300_000)?);
            return Ok(());
        },
        _ => anyhow::bail!("expected --simulate or --imu"),
    };
    with_telemetry("ringil-bridge", |runtime| {
        if imu { dora::run_imu() } else { run(runtime) }
    })
}

fn run(runtime: &tokio::runtime::Runtime) -> Result<()> {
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
    dora::run(|| topic.latest(&subscription))
}
