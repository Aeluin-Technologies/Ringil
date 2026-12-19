//! Single-sensor std_msgs/Float64 subscription over the ROS 2 Zenoh RMW.

use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use dora_ros2_bridge::dora_message::descriptor::RmwZenohCompatibility;
use dora_ros2_bridge::transport::Ros2Qos;
use dora_ros2_bridge::transport::zenoh::compatibility::{
    TypeDescriptionResolver, resolve_message,
};
use dora_ros2_bridge::transport::zenoh::keyexpr::{DataKey, TopicToken};
use dora_ros2_bridge::transport::zenoh::pubsub::{
    NodeSubscription, PubSubError, SubscriptionStats,
};
use dora_ros2_bridge::transport::zenoh::qos::ZenohQosMapping;
use dora_ros2_bridge::transport::zenoh::{Node, deserialize_cdr};
use ringil_core::Reading;

const TOPIC: &str = "/ringil/temperature_celsius";

/// Only the resolved Float64 subscription may supply thermal observations.
pub struct TemperatureStream(NodeSubscription<(Instant, f64)>);

/// Resolved subscription identity and QoS for one simulation domain.
pub struct TemperatureTopic {
    key: DataKey,
    token: TopicToken,
    qos: Ros2Qos,
}

impl TemperatureTopic {
    /// Resolve Float64 against the installed Lyrical type description.
    ///
    /// # Errors
    /// Fails on missing metadata, a foreign type hash or an invalid topic key.
    pub fn new(
        domain: usize,
        resolver: &TypeDescriptionResolver,
    ) -> Result<Self> {
        let identity = resolve_message(
            RmwZenohCompatibility::Rep2016,
            "std_msgs",
            "Float64",
            resolver,
        )?;
        anyhow::ensure!(
            identity.key_hash_component() ==
                "RIHS01_705ba9c3d1a09df43737eb67095534de36fd426c0587779bda2bc51fe790182a",
            "incompatible std_msgs/msg/Float64 identity"
        );
        let key = DataKey::new(domain, TOPIC, &identity)?;
        let qos = Ros2Qos::default();
        let token = TopicToken {
            name: TOPIC.into(),
            type_hash: identity.key_hash_component(),
            type_name: identity.dds_name,
            qos: ZenohQosMapping::from_ros_qos(&qos).to_string(),
        };
        Ok(Self { key, token, qos })
    }

    /// Bind the resolved topic to a latest-only mailbox holding one reading.
    ///
    /// # Errors
    /// Returns an error when the middleware rejects the subscription.
    pub async fn subscribe(self, node: &Node) -> Result<TemperatureStream> {
        Ok(TemperatureStream(
            NodeSubscription::declare(
                node,
                self.key.as_str(),
                self.token,
                &self.qos,
                1,
                12,
                Arc::new(|bytes| {
                    // Capture before the bounded mailbox so a stalled timer
                    // cannot make an old sample look new
                    // when the publisher disappears.
                    let received = Instant::now();
                    deserialize_cdr::<(f64,)>(bytes)
                        .map(|(value,)| (received, value))
                        .map_err(|error| {
                            PubSubError::Decode(error.to_string())
                        })
                }),
            )
            .await?,
        ))
    }
}

impl TemperatureStream {
    /// Snapshot decoder failures and mailbox eviction counts.
    pub fn stats(&self) -> SubscriptionStats {
        self.0.stats()
    }

    /// Drain one pending reading without waiting. An empty mailbox yields
    /// None.
    ///
    /// # Errors
    /// Propagates receiver failures, clock regression, invalid source
    /// timestamps and measurements outside the sensor domain.
    pub fn latest(&self) -> Result<Option<Reading>> {
        self.0
            .try_recv()?
            .map(|((received, value), metadata)| {
                let age = Instant::now()
                    .checked_duration_since(received)
                    .ok_or_else(|| anyhow::anyhow!("local clock regressed"))?;
                Ok(Reading::new(
                    metadata.source_timestamp_ns.try_into()?,
                    value,
                    age,
                )?)
            })
            .transpose()
    }
}
