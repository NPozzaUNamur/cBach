use std::future::Future;
use std::net::SocketAddr;

use mockall::automock;

use tokio::net::{TcpListener, TcpStream};
use cbach_engine::engine::EngineTrait;

use super::connection::{Connection, ConnectionTrait};
use crate::model::error::ServiceError;

const DEFAULT_SOCKET_PORT: u16 = 2138; // BACH in alphabetical order

#[automock]
pub trait SocketListenerTrait<B: EngineTrait + 'static> {

    /// @summary - The constructor of the SocketListener
    ///
    /// @param addr - The address to bind to. Defaults to `127.0.0.1:2138` when
    /// `None`. A port of `0` lets the OS pick an ephemeral port.
    fn new(engine: B, addr: Option<SocketAddr>) -> Self;

    /// @summary - The function that starts listening for incoming messages
    ///
    /// @returns - A Result indicating success or failure
    ///
    /// @note - It starts a thread that listens for incoming messages and parses them into events
    fn listen(&self) -> impl Future<Output=Result<(), ServiceError>>;

}

/// A representation of a listening TCP socket.
///
/// ### Fields
///
/// - `addr`: the address bound by the listener. By default `127.0.0.1:2138`
/// - `engine`: the engine on which apply received action
pub struct SocketListener<B: EngineTrait> {
    addr: SocketAddr,
    engine: B
}

impl<B: EngineTrait + Sync + Send + 'static> SocketListener<B> {

    /// Spawn a task to handle a single accepted connection. Per-connection
    /// failures are logged and never bring the listener down.
    fn spawn_connection(&self, stream: TcpStream, id: usize) {
        let engine = self.engine.clone();
        tokio::spawn(async move {
            let conn = Connection::new(stream, engine, id.to_string());
            if let Err(e) = conn.run().await {
                eprintln!("Error handling connection: {}", e);
            }
        });
    }
}

impl<B: EngineTrait + Sync + Send + 'static> SocketListenerTrait<B> for SocketListener<B> {

    fn new(engine: B, addr: Option<SocketAddr>) -> Self {
        let addr = addr.unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], DEFAULT_SOCKET_PORT)));
        Self {
            addr,
            engine
        }
    }

    async fn listen(&self) -> Result<(), ServiceError> {
        let listener = TcpListener::bind(self.addr).await
            .map_err(|e| ServiceError::BindError(e.to_string()))?;

        println!("Listening on {}", self.addr);
        let mut i = 0;
        loop {
            let (stream, _) = listener.accept().await
                .map_err(|e| ServiceError::AcceptError(e.to_string()))?;
            self.spawn_connection(stream, i);
            i += 1;
        }
    }
}


// ===============
// |    TESTS    |
// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_engine::engine::MockEngineTrait;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpStream;
    use tokio::time::Duration;

    fn make_engine() -> MockEngineTrait {
        MockEngineTrait::default()
    }

    /// Bind an ephemeral port, then release it, returning a currently-free
    /// address the listener can claim.
    async fn free_addr() -> SocketAddr {
        let temp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = temp.local_addr().unwrap();
        drop(temp);
        addr
    }

    // --- new ---

    #[test]
    fn new_should_use_default_addr_when_none() {
        let listener = SocketListener::new(make_engine(), None);
        assert_eq!(listener.addr, SocketAddr::from(([127, 0, 0, 1], DEFAULT_SOCKET_PORT)));
    }

    #[test]
    fn new_should_use_provided_addr_when_some() {
        let addr: SocketAddr = "127.0.0.1:8080".parse().unwrap();
        let listener = SocketListener::new(make_engine(), Some(addr));
        assert_eq!(listener.addr, addr);
    }

    #[test]
    fn new_should_accept_port_zero_without_panicking() {
        // Port 0 is valid: it asks the OS for an ephemeral port at bind time.
        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let listener = SocketListener::new(make_engine(), Some(addr));
        assert_eq!(listener.addr.port(), 0);
    }

    // --- listen ---

    #[tokio::test]
    async fn listen_should_return_error_when_address_is_already_in_use() {
        let occupant = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = occupant.local_addr().unwrap();

        let socket = SocketListener::new(make_engine(), Some(addr));
        let result = socket.listen().await;

        assert!(matches!(result.unwrap_err(), ServiceError::BindError(_)));
    }

    #[tokio::test]
    async fn listen_should_bind_an_ephemeral_port_when_port_is_zero() {
        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let socket = SocketListener::new(make_engine(), Some(addr));
        let server_task = tokio::spawn(async move { socket.listen().await });

        // The listener stays up (bind to :0 succeeds, then it loops on accept).
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!server_task.is_finished(), "listener should keep running on an ephemeral port");
        server_task.abort();
    }

    #[tokio::test]
    async fn listen_should_accept_incoming_connection_and_spawn_handler() {
        let addr = free_addr().await;

        let mut bb = make_engine();
        bb.expect_clone().return_once(|| MockEngineTrait::default());

        let socket = SocketListener::new(bb, Some(addr));
        let server_task = tokio::spawn(async move { socket.listen().await });

        tokio::time::sleep(Duration::from_millis(50)).await;

        let client = TcpStream::connect(addr).await;
        assert!(client.is_ok(), "client should connect to the listener");

        tokio::time::sleep(Duration::from_millis(50)).await;
        server_task.abort();
    }

    #[tokio::test]
    async fn listen_should_log_and_survive_a_failing_connection() {
        let addr = free_addr().await;

        let mut bb = make_engine();
        bb.expect_clone().returning(MockEngineTrait::default);

        let socket = SocketListener::new(bb, Some(addr));
        let server_task = tokio::spawn(async move { socket.listen().await });

        tokio::time::sleep(Duration::from_millis(50)).await;

        // Announce a frame larger than the protocol allows: the spawned
        // connection's `run` fails, exercising the per-connection error-logging
        // branch — which must not bring the listener down. (A merely undecodable
        // *agent* no longer does: it is answered on the reply's error channel.)
        let mut client = TcpStream::connect(addr).await.unwrap();
        let oversized = (cbach_core::protocol::frame::MAX_FRAME_LEN as u32 + 1).to_be_bytes();
        client.write_all(&oversized).await.unwrap();

        tokio::time::sleep(Duration::from_millis(50)).await;

        // The listener survived and still accepts new connections.
        let second = TcpStream::connect(addr).await;
        assert!(second.is_ok(), "listener should survive a failing connection");

        tokio::time::sleep(Duration::from_millis(50)).await;
        server_task.abort();
    }
}