//! Route peer traffic over a caller-configured Zenoh session.

use std::sync::Arc;

use anyhow::Result;
use passerelle::ringil::swarm::v1::RingilFrame;
use tokio::sync::mpsc;
use zenoh::{Config, Result as ZResult, Session};

use crate::net::crypto::PayloadEncryptor;

/// Defines the routing topology for a message.
#[derive(Debug, Clone, Copy)]
pub enum SwarmTarget {
    /// Broadcast to the entire swarm.
    Global,
    /// Multicast to a specific sub-group/mission cluster.
    Cluster(u32),
    /// Unicast to a specific drone.
    Node(u32),
}

impl SwarmTarget {
    /// Generates the Zenoh key expression for publishing.
    fn to_key_expr(self, sender_id: u32) -> String {
        match self {
            SwarmTarget::Global => format!("ringil/swarm/global/{sender_id}"),
            SwarmTarget::Cluster(cid) => {
                format!("ringil/swarm/cluster/{cid}/{sender_id}")
            },
            SwarmTarget::Node(target_id) => {
                format!("ringil/swarm/node/{target_id}/{sender_id}")
            },
        }
    }
}

/// One local peer and its shared payload key. The caller owns network
/// isolation.
pub struct SwarmNode {
    session: Session,
    encryptor: Arc<PayloadEncryptor>,
    /// Expected source on publication and local unicast destination.
    pub drone_id: u32,
}

impl SwarmNode {
    /// Deployment owns discovery and interface policy.
    ///
    /// # Errors
    /// Returns the Zenoh error if the requested session cannot be opened.
    pub async fn new(
        drone_id: u32,
        tpm_key: &[u8; 32],
        config: Config,
    ) -> ZResult<Self> {
        let session = zenoh::open(config).await?;
        let encryptor = Arc::new(PayloadEncryptor::new(tpm_key));

        Ok(Self {
            session,
            encryptor,
            drone_id,
        })
    }

    /// Encrypts and publishes a frame to a specific swarm topology.
    ///
    /// # Errors
    /// Rejects a foreign source ID, serialization or encryption failure, or
    /// a failed Zenoh write. Acceptance does not imply remote delivery.
    pub async fn publish(
        &self,
        target: SwarmTarget,
        frame: RingilFrame,
    ) -> Result<()> {
        anyhow::ensure!(
            frame.source_node_id == self.drone_id,
            "inconsistent sender id"
        );
        let payload = self.encryptor.encrypt(&frame)?;
        let key_expr = target.to_key_expr(self.drone_id);

        self.session
            .put(&key_expr, payload)
            .await
            .map_err(|e| anyhow::anyhow!("Zenoh publish failed: {}", e))?;

        Ok(())
    }

    /// Subscribes to messages relevant to this node.
    /// The bounded receiver merges global, unicast and optional cluster
    /// traffic. Invalid frames are dropped. Dropping the receiver stops
    /// its readers.
    ///
    /// # Errors
    /// Fails if any requested subscription cannot be declared.
    pub async fn subscribe_system(
        &self,
        current_cluster: Option<u32>,
    ) -> Result<mpsc::Receiver<RingilFrame>> {
        // Can handle bursts from 3 combined topics.
        let (tx, rx) = mpsc::channel(100);

        let mut topics = vec![
            "ringil/swarm/global/*".to_string(),
            format!("ringil/swarm/node/{}/*", self.drone_id),
        ];

        if let Some(cid) = current_cluster {
            topics.push(format!("ringil/swarm/cluster/{cid}/*"));
        }

        for topic in topics {
            let tx_clone = tx.clone();
            let encryptor = Arc::clone(&self.encryptor);
            let topic_name = topic.clone();

            let subscriber =
                self.session.declare_subscriber(&topic).await.map_err(
                    |e| {
                        anyhow::anyhow!(
                            "Failed to declare subscriber on {topic}: {e}"
                        )
                    },
                )?;

            // Spawn an independent task for each Zenoh subscription.
            tokio::spawn(async move {
                loop {
                    let sample = tokio::select! {
                        () = tx_clone.closed() => break,
                        result = subscriber.recv_async() => match result {
                            Ok(sample) => sample,
                            Err(error) => {
                                tracing::warn!(%error, "subscription closed");
                                break;
                            },
                        }
                    };
                    let payload_bytes = sample.payload().to_bytes();

                    match encryptor.decrypt(&payload_bytes) {
                        Ok(frame) => {
                            if sample
                                .key_expr()
                                .as_str()
                                .rsplit('/')
                                .next()
                                .and_then(|id| id.parse::<u32>().ok()) !=
                                Some(frame.source_node_id)
                            {
                                tracing::warn!(
                                    ?topic_name,
                                    "inconsistent frame origin"
                                );
                                continue;
                            }
                            if tx_clone.send(frame).await.is_err() {
                                tracing::info!(?topic_name, "receiver closed");
                                break;
                            }
                        },
                        Err(_) => {
                            tracing::warn!(
                                ?topic_name,
                                "dropped unauthorized packet"
                            );
                        },
                    }
                }
            });
        }

        Ok(rx)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn subscriptions_filter_cluster_and_reject_wrong_sender() -> Result<()> {
    let config = Config::from_json5(
        r#"{
        listen: {endpoints: []}, connect: {endpoints: []},
        scouting: {multicast: {enabled: false}, gossip: {enabled: false}}
    }"#,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let node = SwarmNode::new(7, &rand::random(), config)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut rx = node.subscribe_system(Some(3)).await?;
    let frame = RingilFrame {
        source_node_id: 7,
        ..Default::default()
    };
    assert!(
        node.publish(SwarmTarget::Global, RingilFrame::default())
            .await
            .is_err()
    );
    node.session
        .put("ringil/swarm/global/8", node.encryptor.encrypt(&frame)?)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    node.publish(SwarmTarget::Cluster(4), frame.clone()).await?;
    node.publish(SwarmTarget::Node(8), frame.clone()).await?;
    for target in [
        SwarmTarget::Global,
        SwarmTarget::Cluster(3),
        SwarmTarget::Node(7),
    ] {
        node.publish(target, frame.clone()).await?;
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
                .await?,
            Some(frame.clone())
        );
    }
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), rx.recv())
            .await
            .is_err()
    );
    Ok(())
}
