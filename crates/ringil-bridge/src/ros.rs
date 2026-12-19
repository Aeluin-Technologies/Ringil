//! Single-sensor std_msgs/Float64 subscription over the ROS 2 Zenoh RMW.

use anyhow::Result;
use dora_ros2_bridge::{
    dora_message::descriptor::RmwZenohCompatibility,
    transport::{
        Ros2Qos,
        zenoh::{
            Node,
            compatibility::{TypeDescriptionResolver, resolve_message},
            deserialize_cdr,
            keyexpr::{DataKey, TopicToken},
            pubsub::{NodeSubscription, PubSubError, SubscriptionStats},
            qos::ZenohQosMapping,
        },
    },
};
use ringil_core::Reading;
use std::{sync::Arc, time::Instant};

const TOPIC: &str = "/ringil/temperature_celsius";

/// Only the resolved Float64 subscription may supply thermal observations.
pub struct TemperatureStream(NodeSubscription<(Instant, f64)>);

pub struct TemperatureTopic {
    key: DataKey,
    token: TopicToken,
    qos: Ros2Qos,
}

impl TemperatureTopic {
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
            identity.key_hash_component()
                == "RIHS01_705ba9c3d1a09df43737eb67095534de36fd426c0587779bda2bc51fe790182a",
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
                    // Capture before the bounded mailbox so a stalled timer cannot
                    // make an old sample look new when the publisher disappears.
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
    pub fn stats(&self) -> SubscriptionStats {
        self.0.stats()
    }

    pub fn latest(&self) -> Result<Option<Reading>> {
        self.0
            .try_recv()?
            .map(|((received, value), metadata)| {
                let age = Instant::now()
                    .checked_duration_since(received)
                    .ok_or_else(|| anyhow::anyhow!("local clock regressed"))?;
                Reading::new(
                    metadata.source_timestamp_ns.try_into()?,
                    value,
                    age,
                )
            })
            .transpose()
    }
}
