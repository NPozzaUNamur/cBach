//! # Test support
//!
//! Helpers for exercising a client against a **real** service, in-process and
//! over a real socket. Every long-running client wants the same three, and they
//! were duplicated in two places before this module existed.
//!
//! [`reserve_port`] and [`start_service_on`] are deliberately separate from
//! [`start_service`]: holding an address whose service does not exist *yet* is
//! how a test drives a client's reconnection path, by starting the service only
//! after the client has already failed to reach it.
//!
//! Available to this crate's own tests, and to dependents through the
//! `test-support` feature.
//!
//! ## Example
//!
//! ```no_run
//! # async fn run() {
//! use cbach_client_kit::testing::{reserve_port, start_service_on};
//!
//! // A client started now will find nothing listening…
//! let addr = reserve_port().await;
//! // …until this line, which is what makes the recovery observable.
//! start_service_on(addr).await;
//! # }
//! ```

use std::net::SocketAddr;
use std::time::Duration;

use cbach_engine::engine::create_engine;
use cbach_service::communication::socket_listener::{SocketListener, SocketListenerTrait};

/// How long to wait for a freshly spawned listener to start accepting.
const ACCEPT_GRACE: Duration = Duration::from_millis(50);

/// Reserve an ephemeral port and release it, returning the address.
///
/// # Returns
///
/// An address nothing is listening on — suitable either for
/// [`start_service_on`] later, or for testing a client against an absent
/// service.
pub async fn reserve_port() -> SocketAddr {
    let temp = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind an ephemeral port");
    let addr = temp.local_addr().expect("read the bound address");
    drop(temp);
    addr
}

/// Start a service on `addr` and wait for its listener to accept.
///
/// # Arguments
///
/// - `addr`: an address obtained from [`reserve_port`].
pub async fn start_service_on(addr: SocketAddr) {
    let socket = SocketListener::new(create_engine(), Some(addr));
    tokio::spawn(async move { socket.listen().await });
    tokio::time::sleep(ACCEPT_GRACE).await;
}

/// Start a service on a fresh ephemeral port.
///
/// # Returns
///
/// The address the service is listening on.
pub async fn start_service() -> SocketAddr {
    let addr = reserve_port().await;
    start_service_on(addr).await;
    addr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reserve_port_should_return_an_address_nothing_is_serving() {
        let addr = reserve_port().await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
    }

    #[tokio::test]
    async fn start_service_should_return_a_reachable_address() {
        let addr = start_service().await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_ok());
    }

    #[tokio::test]
    async fn start_service_on_should_serve_a_previously_reserved_port() {
        let addr = reserve_port().await;
        start_service_on(addr).await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_ok());
    }
}
