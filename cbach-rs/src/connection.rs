//! # Connection
//!
//! A single live link to one cBach service. [`Connection`] owns a [`Transport`]
//! and exposes the agent round-trip via [`Connection::run`], which sends a whole
//! [`Agent`] and returns its [`AgentResolving`] — the variable bindings the agent
//! produced.

use tokio::sync::Mutex;

use cbach_core::model::{agent::Agent, agent_resolving::AgentResolving};

use crate::error::ClientError;
use crate::transport::Transport;

/// A single connection to a service, carrying one request at a time.
///
/// The transport is held behind a [`Mutex`] so the `&self` [`run`](Connection::run)
/// method can drive it; this also serialises in-flight requests, matching the
/// one-request-at-a-time wire protocol.
pub struct Connection<T>
where
    T: Transport,
{
    transport: Mutex<T>,
}

impl<T> Connection<T>
where
    T: Transport,
{
    /// Wrap an established `transport` in a connection.
    pub fn new(transport: T) -> Self {
        Self { transport: Mutex::new(transport) }
    }

    /// Send `agent` and await its [`AgentResolving`] (the variable bindings).
    pub async fn run(&self, agent: Agent) -> Result<AgentResolving, ClientError> {
        self.transport.lock().await.request(agent).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockTransport;
    use cbach_core::model::{action::Action, matching::Bindings};

    // A mock transport whose `request` returns `reply` once.
    fn transport_returning(
        reply: Result<AgentResolving, ClientError>,
    ) -> MockTransport {
        let mut transport = MockTransport::new();
        transport
            .expect_request()
            .times(1)
            .return_once(move |_agent| Box::pin(async move { reply }));
        transport
    }

    fn resolving(var: &str, value: &str) -> AgentResolving {
        let mut bindings = Bindings::new();
        bindings.insert(var.into(), value.into());
        AgentResolving::new(bindings)
    }

    #[tokio::test]
    async fn run_should_return_the_resolving_from_the_transport() {
        let res = resolving("n", "alice");
        let transport = transport_returning(Ok(res.clone()));
        let connection = Connection::new(transport);

        let result = connection.run(Agent::Primitive(Action::ask("x".into()))).await;

        assert_eq!(result.unwrap(), res);
    }

    #[tokio::test]
    async fn run_should_propagate_a_transport_error() {
        let transport = transport_returning(Err(ClientError::Transport("down".into())));
        let connection = Connection::new(transport);

        let result = connection.run(Agent::Primitive(Action::tell("t".into()))).await;

        assert!(matches!(result.unwrap_err(), ClientError::Transport(_)));
    }
}
