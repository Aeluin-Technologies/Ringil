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
            pubsub::{NodePublisher, NodeSubscription, PubSubError},
            qos::ZenohQosMapping,
        },
    },
};
use ringil_core::Reading;
use std::sync::Arc;

const TOPIC: &str = "/ringil/temperature_celsius";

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

    pub async fn subscribe(
        &self,
        node: &Node,
    ) -> Result<NodeSubscription<f64>> {
        Ok(NodeSubscription::declare(
            node,
            self.key.as_str(),
            self.token.clone(),
            &self.qos,
            1,
            12,
            Arc::new(|bytes| {
                deserialize_cdr::<(f64,)>(bytes)
                    .map(|(value,)| value)
                    .map_err(|error| PubSubError::Decode(error.to_string()))
            }),
        )
        .await?)
    }

    pub async fn publisher(&self, node: &Node) -> Result<NodePublisher> {
        Ok(NodePublisher::declare(
            node,
            self.key.as_str(),
            self.token.clone(),
            &self.qos,
        )
        .await?)
    }

    pub fn latest(
        &self,
        subscription: &NodeSubscription<f64>,
    ) -> Result<Option<Reading>> {
        subscription
            .try_recv()?
            .map(|(value, metadata)| {
                Reading::new(metadata.source_timestamp_ns.try_into()?, value)
            })
            .transpose()
    }
}
