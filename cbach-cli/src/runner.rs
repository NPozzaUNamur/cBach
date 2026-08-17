//! Running parsed agents against a service.
//!
//! The REPL depends on the [`AgentRunner`] trait (not a concrete client), so it
//! can be unit-tested with a stub. [`BlockingRunner`] is the production
//! implementation over `cbach-rs`'s synchronous [`BlockingClient`].

use std::net::SocketAddr;

use cbach_core::model::{agent::Agent, agent_resolving::AgentResolving};
use cbach_rs::blocking::BlockingClient;
use cbach_rs::{ClientConfig, ClientError};

/// Sends a parsed agent to a service and returns its resolving.
pub trait AgentRunner {
    /// Run `agent` and return its [`AgentResolving`], or a [`ClientError`].
    fn run(&self, agent: Agent) -> Result<AgentResolving, ClientError>;
}

/// Factory that builds a runner for a target address — used to (re)connect.
pub type ConnectFn = Box<dyn Fn(SocketAddr) -> Result<Box<dyn AgentRunner>, ClientError>>;

/// Production runner backed by a [`BlockingClient`].
pub struct BlockingRunner {
    client: BlockingClient,
}

impl BlockingRunner {
    /// Build a runner targeting `addr`.
    ///
    /// This does not open a socket (the client connects per request); it only
    /// fails if the underlying runtime cannot be created.
    pub fn connect(addr: SocketAddr) -> Result<Self, ClientError> {
        let client = BlockingClient::new(ClientConfig { addr })?;
        Ok(Self { client })
    }
}

impl AgentRunner for BlockingRunner {
    fn run(&self, agent: Agent) -> Result<AgentResolving, ClientError> {
        self.client.run(agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocking_runner_should_build_without_a_service() {
        // Building only creates the runtime/client; no socket is opened here.
        let addr: SocketAddr = "127.0.0.1:2138".parse().unwrap();
        assert!(BlockingRunner::connect(addr).is_ok());
    }
}
