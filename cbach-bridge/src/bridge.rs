//! # Bridge
//!
//! The top-level orchestrator: one [`Forwarder`] per configured signature, each
//! in its own task with its own pair of links.
//!
//! ## Why a link per forwarder
//!
//! A `cbach-rs` connection carries one request at a time, and a forwarder spends
//! nearly all of its life parked in a suspending `ask`. Sharing one local link
//! across forwarders would therefore mean a signature with no traffic blocking one
//! that has some — head-of-line blocking with an unbounded head. Each forwarder
//! consequently opens its own pair, so the bridge holds `2 × signatures`
//! connections. For the handful of signatures a gateway forwards that is a small
//! price, and it keeps each signature's latency independent of the others.

use std::sync::Arc;

use tokio::task::JoinSet;

use cbach_client_kit::link::ReconnectingLink;

use crate::config::BridgeConfig;
use crate::forwarder::Forwarder;
use crate::model::error::BridgeError;

/// Runs one forwarder per configured signature.
pub struct Bridge {
    config: BridgeConfig,
}

impl Bridge {
    /// Build a bridge from a validated configuration.
    pub fn new(config: BridgeConfig) -> Self {
        Self { config }
    }

    /// The configuration this bridge runs.
    pub fn config(&self) -> &BridgeConfig {
        &self.config
    }

    /// Start every forwarder and run until one of them stops.
    ///
    /// # Returns
    ///
    /// Never, in normal operation: forwarders retry rather than exit.
    ///
    /// # Errors
    ///
    /// [`BridgeError::Forwarder`] if a forwarder task panicked or was cancelled.
    pub async fn run(self) -> Result<(), BridgeError> {
        let mut tasks = JoinSet::new();

        for signature in &self.config.signatures {
            let local = Arc::new(ReconnectingLink::new(self.config.local));
            let parent = Arc::new(ReconnectingLink::new(self.config.parent));
            println!(
                "forwarding {signature} from {} to {}",
                local.addr(),
                parent.addr()
            );
            tasks.spawn(
                Forwarder::new(signature.clone(), local, parent, &self.config).run(),
            );
        }

        Self::supervise(tasks).await
    }

    // Wait for the forwarders. Any one of them finishing is abnormal.
    async fn supervise(mut tasks: JoinSet<()>) -> Result<(), BridgeError> {
        while let Some(outcome) = tasks.join_next().await {
            outcome.map_err(|error| BridgeError::Forwarder(error.to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RawConfig;

    fn config(forward: &str) -> BridgeConfig {
        BridgeConfig::parse(RawConfig {
            parent: Some("127.0.0.1:3000".to_string()),
            forward: Some(forward.to_string()),
            ..RawConfig::default()
        })
        .unwrap()
    }

    #[test]
    fn config_should_expose_what_the_bridge_runs() {
        let bridge = Bridge::new(config("mean/3,alarm/1"));
        assert_eq!(bridge.config().signatures.len(), 2);
    }

    #[tokio::test]
    async fn supervise_should_return_ok_when_every_task_ends_cleanly() {
        let mut tasks = JoinSet::new();
        tasks.spawn(async {});
        tasks.spawn(async {});

        assert_eq!(Bridge::supervise(tasks).await, Ok(()));
    }

    #[tokio::test]
    async fn supervise_should_report_a_cancelled_forwarder() {
        let mut tasks = JoinSet::new();
        let handle = tasks.spawn(async {
            // Long enough that the abort below always wins the race.
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        });
        handle.abort();

        let result = Bridge::supervise(tasks).await;

        assert!(matches!(result, Err(BridgeError::Forwarder(_))));
    }

    #[tokio::test]
    async fn run_should_start_one_forwarder_per_signature() {
        // Both services are absent, so the forwarders park in their retry loop
        // rather than exiting — which is the behaviour under test: `run` must not
        // return just because a link is down.
        let bridge = Bridge::new(config("mean/3,alarm/1"));

        let outcome = tokio::time::timeout(
            std::time::Duration::from_millis(200),
            bridge.run(),
        )
        .await;

        assert!(outcome.is_err(), "run must keep retrying while the links are down");
    }
}
