//! # Link
//!
//! A client's seam to a service. A [`Link`] runs one agent and returns its
//! bindings — the whole of what a long-running client needs from `cbach-rs`,
//! expressed as a trait so its logic can be unit-tested without a socket.
//!
//! [`ReconnectingLink`] is the production implementation: it connects lazily, and
//! drops a connection that failed at the byte level so the next call opens a fresh
//! one. It does **not** retry by itself — retrying is the caller's decision,
//! because only the caller knows whether re-running the step is safe.
//!
//! One request at a time. A link holds its connection behind a mutex, so a client
//! that must keep two primitives parked at once (a suspending `get` and a
//! suspending `nask`, say) needs **one link each**. Relatedly: never drop a call
//! to [`Link::run`] mid-flight — the request has been written, and abandoning it
//! leaves the reply on the socket for the next call to misread. Give each parked
//! primitive its own task rather than cancelling one in a `select!`.
//!
//! ## Example
//!
//! ```no_run
//! use cbach_client_kit::link::{Link, ReconnectingLink};
//! use cbach_rs::builder::tell;
//!
//! # async fn run() -> Result<(), cbach_rs::ClientError> {
//! let link = ReconnectingLink::new("127.0.0.1:2138".parse().unwrap());
//! link.run(tell("token")).await?;
//! # Ok(())
//! # }
//! ```

use std::future::Future;
use std::net::SocketAddr;

#[cfg(any(test, feature = "mock"))]
use mockall::automock;
use tokio::sync::Mutex;

use cbach_core::model::{agent::Agent, agent_resolving::AgentResolving};
use cbach_rs::{Client, ClientError, Connection, transport::TcpTransport};

/// One agent round-trip with a service.
///
/// `MockLink` is generated for this crate's own tests, and for a dependent's
/// tests when it enables the `mock` feature.
#[cfg_attr(any(test, feature = "mock"), automock)]
pub trait Link: Send + Sync {
    /// Send `agent` and await the bindings it produced.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]: transient link failures ([`is_transient`]) as well as
    /// coordination failures reported by the service.
    fn run(
        &self,
        agent: Agent,
    ) -> impl Future<Output = Result<AgentResolving, ClientError>> + Send;
}

/// Whether a failure is worth retrying.
///
/// Only failures of the *link* are: a service that is down, or a connection that
/// broke mid-request. A coordination failure is the service's considered answer,
/// and a protocol failure means the two ends disagree about the bytes — retrying
/// either would spin forever on the same outcome.
///
/// # Example
///
/// ```rust
/// use cbach_client_kit::link::is_transient;
/// use cbach_rs::ClientError;
///
/// assert!(is_transient(&ClientError::Connect("refused".into())));
/// assert!(!is_transient(&ClientError::Protocol("bad tag".into())));
/// ```
pub fn is_transient(error: &ClientError) -> bool {
    matches!(error, ClientError::Connect(_) | ClientError::Transport(_))
}

/// A [`Link`] that opens its connection on first use and re-opens it after a
/// byte-level failure.
pub struct ReconnectingLink {
    client: Client,
    /// The live connection, or `None` before the first call and after a failure
    /// that makes the stream untrustworthy.
    connection: Mutex<Option<Connection<TcpTransport>>>,
}

impl ReconnectingLink {
    /// A link to the service at `addr`; no connection is opened yet.
    pub fn new(addr: SocketAddr) -> Self {
        Self { client: Client::with_addr(addr), connection: Mutex::new(None) }
    }

    /// The address this link targets.
    pub fn addr(&self) -> SocketAddr {
        self.client.addr()
    }
}

impl Link for ReconnectingLink {
    async fn run(&self, agent: Agent) -> Result<AgentResolving, ClientError> {
        let mut guard = self.connection.lock().await;

        if guard.is_none() {
            *guard = Some(self.client.connect().await?);
        }
        let result = guard
            .as_ref()
            .expect("a connection was just established")
            .run(agent)
            .await;

        // Keep the connection only when the failure was the service's answer.
        // A transport failure means the stream is gone; a protocol failure means
        // the stream may be misaligned. Both are healed by reconnecting.
        if matches!(result, Err(ref error) if !matches!(error, ClientError::Coordination(_))) {
            *guard = None;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::coordination_error::CoordinationError;
    use cbach_rs::builder::{ask, ask_within, millis, tell};
    use tokio::net::TcpListener;

    use crate::testing::start_service;

    #[tokio::test]
    async fn addr_should_report_the_configured_address() {
        let addr: SocketAddr = "127.0.0.1:9999".parse().unwrap();
        assert_eq!(ReconnectingLink::new(addr).addr(), addr);
    }

    #[tokio::test]
    async fn run_should_error_when_the_service_is_absent() {
        // Nothing is bound here, so connecting must fail.
        let link = ReconnectingLink::new("127.0.0.1:1".parse().unwrap());

        let result = link.run(tell("token")).await;

        assert!(matches!(result, Err(ClientError::Connect(_))));
    }

    #[tokio::test]
    async fn run_should_reach_a_live_service() {
        let link = ReconnectingLink::new(start_service().await);

        assert!(link.run(tell("token")).await.is_ok());
    }

    #[tokio::test]
    async fn run_should_reuse_one_connection_across_calls() {
        let link = ReconnectingLink::new(start_service().await);

        // The second call must see the first's effect, which is only possible if
        // both reached the same service; and the connection is kept, not reopened.
        assert!(link.run(tell("token")).await.is_ok());
        assert!(link.run(ask("token")).await.is_ok());
        assert!(link.connection.lock().await.is_some());
    }

    #[tokio::test]
    async fn run_should_keep_the_connection_after_a_coordination_failure() {
        let link = ReconnectingLink::new(start_service().await);

        // An ask for a term that never arrives fails as a coordination timeout,
        // which is an answer — the connection stays usable.
        let result = link.run(ask_within("absent", millis(50))).await;

        assert!(matches!(
            result,
            Err(ClientError::Coordination(CoordinationError::Timeout(_)))
        ));
        assert!(link.connection.lock().await.is_some());
    }

    #[tokio::test]
    async fn run_should_drop_the_connection_after_a_transport_failure() {
        let addr = start_service().await;
        let link = ReconnectingLink::new(addr);
        assert!(link.run(tell("token")).await.is_ok());

        // Replace the live connection with one whose peer is already gone.
        {
            let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let dead_addr = dead.local_addr().unwrap();
            let accepted = tokio::spawn(async move { dead.accept().await.unwrap() });
            let transport = TcpTransport::connect(dead_addr).await.unwrap();
            drop(accepted.await.unwrap());
            *link.connection.lock().await = Some(Connection::new(transport));
        }

        let result = link.run(tell("token")).await;

        assert!(matches!(result, Err(ClientError::Transport(_))));
        assert!(link.connection.lock().await.is_none(), "a broken link must be dropped");
    }

    #[tokio::test]
    async fn run_should_reconnect_after_a_dropped_connection() {
        let link = ReconnectingLink::new(start_service().await);
        assert!(link.run(tell("token")).await.is_ok());

        // Simulate the aftermath of a failure, then confirm the next call heals.
        *link.connection.lock().await = None;

        assert!(link.run(ask("token")).await.is_ok());
        assert!(link.connection.lock().await.is_some());
    }

    #[test]
    fn is_transient_should_select_only_link_failures() {
        assert!(is_transient(&ClientError::Connect("refused".into())));
        assert!(is_transient(&ClientError::Transport("reset".into())));
        assert!(!is_transient(&ClientError::Protocol("bad tag".into())));
        assert!(!is_transient(&ClientError::Coordination(
            CoordinationError::Timeout("ask(x)".into())
        )));
    }
}
