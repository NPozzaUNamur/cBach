//! # Blocking client
//!
//! A synchronous wrapper around [`Client`] for callers without an async runtime
//! (e.g. a CLI). It owns a `tokio` runtime and drives the async API via
//! `block_on`.
//!
//! **Do not** call these methods from inside an existing async context — they
//! block the current thread on an owned runtime. Gated behind the `blocking`
//! feature (enabled by default).

use tokio::runtime::Runtime;

use cbach_core::model::{agent::Agent, agent_resolving::AgentResolving};

use crate::client::{Client, ClientConfig};
use crate::error::ClientError;

/// A blocking façade over [`Client`].
pub struct BlockingClient {
    client: Client,
    runtime: Runtime,
}

impl BlockingClient {
    /// Build a blocking client from a configuration, creating an owned runtime.
    ///
    /// # Errors
    ///
    /// [`ClientError::Connect`] if the runtime cannot be created.
    pub fn new(config: ClientConfig) -> Result<Self, ClientError> {
        let runtime = Runtime::new().map_err(|e| ClientError::Connect(e.to_string()))?;
        Ok(Self { client: Client::new(config), runtime })
    }

    /// Send `agent` and block until its [`AgentResolving`] is available.
    pub fn run(&self, agent: Agent) -> Result<AgentResolving, ClientError> {
        self.runtime.block_on(self.client.run(agent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_should_build_a_blocking_client() {
        assert!(BlockingClient::new(ClientConfig::default()).is_ok());
    }
}
