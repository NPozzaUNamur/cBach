//! # Client
//!
//! The developer's entry point: a [`Client`] holds a [`ClientConfig`] (the
//! service address) and opens [`Connection`]s. Because the service evaluates a
//! whole agent server-side, one connection per agent is sufficient — no
//! client-side composition or connection fan-out is required.

use std::net::SocketAddr;

use cbach_core::model::{agent::Agent, agent_resolving::AgentResolving};

use crate::connection::Connection;
use crate::error::ClientError;
use crate::transport::TcpTransport;

/// Default service port — "BACH" in alphabetical order, matching `cbach-service`.
const DEFAULT_PORT: u16 = 2138;

/// Connection settings for a [`Client`].
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Address of the cBach service to connect to.
    pub addr: SocketAddr,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self { addr: SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)) }
    }
}

/// A handle to a cBach service.
///
/// ## Example
///
/// ```no_run
/// use cbach_rs::{Client, builder::tell};
///
/// # async fn run() -> Result<(), cbach_rs::ClientError> {
/// let client = Client::default();
/// let resolving = client.run(tell("token")).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default)]
pub struct Client {
    config: ClientConfig,
}

impl Client {
    /// Build a client from an explicit configuration.
    pub fn new(config: ClientConfig) -> Self {
        Self { config }
    }

    /// Build a client targeting `addr`.
    pub fn with_addr(addr: SocketAddr) -> Self {
        Self { config: ClientConfig { addr } }
    }

    /// The configured service address.
    pub fn addr(&self) -> SocketAddr {
        self.config.addr
    }

    /// Open a new [`Connection`] to the configured service.
    ///
    /// # Errors
    ///
    /// [`ClientError::Connect`] if the TCP connection cannot be established.
    pub async fn connect(&self) -> Result<Connection<TcpTransport>, ClientError> {
        let transport = TcpTransport::connect(self.config.addr).await?;
        Ok(Connection::new(transport))
    }

    /// Open a connection, send `agent`, and return its [`AgentResolving`].
    ///
    /// Convenience for one-shot use; reuse a [`Connection`] for several agents.
    pub async fn run(&self, agent: Agent) -> Result<AgentResolving, ClientError> {
        self.connect().await?.run(agent).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_should_target_the_default_port() {
        assert_eq!(ClientConfig::default().addr.port(), DEFAULT_PORT);
        assert_eq!(Client::default().addr().port(), DEFAULT_PORT);
    }

    #[test]
    fn with_addr_should_set_the_configured_address() {
        let addr: SocketAddr = "127.0.0.1:9000".parse().unwrap();
        assert_eq!(Client::with_addr(addr).addr(), addr);
    }

    #[tokio::test]
    async fn connect_should_error_when_no_service_is_listening() {
        // Nothing is bound here, so the connection must fail to establish.
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let result = Client::with_addr(addr).connect().await;
        assert!(matches!(result, Err(ClientError::Connect(_))));
    }
}
