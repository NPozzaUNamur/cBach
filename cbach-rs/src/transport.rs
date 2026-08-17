//! # Transport
//!
//! The byte round-trip seam between the client and a cBach service: send an
//! [`Agent`], receive its [`AgentResolving`]. The [`Transport`] trait abstracts
//! the medium (so it is swappable and mockable); [`TcpTransport`] is the TCP
//! implementation built on `cbach_core::protocol`.

use std::future::Future;
use std::net::SocketAddr;

use bytes::BytesMut;
use mockall::automock;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use cbach_core::{
    model::{agent::Agent, agent_resolving::AgentResolving, reply::Reply},
    protocol::{
        frame::{frame, take_frame},
        from_bytes::FromBytes,
        to_bytes::ToBytes,
    },
};

use crate::error::ClientError;

/// One request/response round-trip with a service.
#[automock]
pub trait Transport {
    /// Send `agent` and await its [`AgentResolving`].
    ///
    /// # Errors
    ///
    /// - [`ClientError::Transport`] on an IO failure or a closed connection.
    /// - [`ClientError::Protocol`] if the reply cannot be decoded.
    fn request(
        &mut self,
        agent: Agent,
    ) -> impl Future<Output = Result<AgentResolving, ClientError>> + Send;
}

/// A [`Transport`] over a `tokio` TCP stream.
pub struct TcpTransport {
    stream: TcpStream,
    /// Bytes read but not yet consumed. A read may return part of a reply, or a
    /// reply plus the head of the next one, so the leftovers must survive across
    /// calls to [`Transport::request`].
    buffer: BytesMut,
}

impl TcpTransport {
    /// Open a TCP connection to `addr`.
    ///
    /// # Errors
    ///
    /// [`ClientError::Connect`] if the connection cannot be established.
    pub async fn connect(addr: SocketAddr) -> Result<Self, ClientError> {
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|e| ClientError::Connect(e.to_string()))?;
        Ok(Self { stream, buffer: BytesMut::with_capacity(1024) })
    }

    // Read until the buffer holds one whole reply frame, and take its payload.
    async fn read_frame(&mut self) -> Result<bytes::Bytes, ClientError> {
        loop {
            if let Some(payload) = take_frame(&mut self.buffer).map_err(ClientError::Protocol)? {
                return Ok(payload);
            }
            let n = self
                .stream
                .read_buf(&mut self.buffer)
                .await
                .map_err(|e| ClientError::Transport(e.to_string()))?;
            if n == 0 {
                return Err(ClientError::Transport("connection closed by server".into()));
            }
        }
    }
}

impl Transport for TcpTransport {
    async fn request(&mut self, agent: Agent) -> Result<AgentResolving, ClientError> {
        self.stream
            .write_all(&frame(&agent.to_bytes()))
            .await
            .map_err(|e| ClientError::Transport(e.to_string()))?;

        let payload = self.read_frame().await?;

        // The reply envelope carries the service's error channel: a failure is
        // reported here rather than by closing the connection.
        match Reply::from_bytes(&payload).map_err(ClientError::Protocol)? {
            Reply::Resolved(resolving) => Ok(resolving),
            Reply::Failed(error) => Err(ClientError::Coordination(error)),
            Reply::Malformed(message) => Err(ClientError::Protocol(format!(
                "service rejected the request: {message}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::BufMut;
    use cbach_core::model::{
        action::Action, coordination_error::CoordinationError, matching::Bindings,
    };
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn request_should_error_when_server_closes_without_replying() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // Accept, consume the request, then close without sending a reply.
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 64];
            let _ = stream.read(&mut buffer).await;
            drop(stream);
        });

        let mut transport = TcpTransport::connect(addr).await.unwrap();
        let result = transport
            .request(Agent::Primitive(Action::tell("x".into())))
            .await;

        assert!(matches!(result, Err(ClientError::Transport(_))));
    }

    // Accept one connection, consume the request, then reply with `reply_bytes`
    // exactly as given (already framed, or deliberately not).
    fn serve_once(listener: TcpListener, reply_bytes: Vec<u8>) {
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 256];
            let _ = stream.read(&mut buffer).await;
            stream.write_all(&reply_bytes).await.unwrap();
            // Keep the stream open long enough for the client to read.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        });
    }

    async fn request_against(reply_bytes: Vec<u8>) -> Result<AgentResolving, ClientError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        serve_once(listener, reply_bytes);

        let mut transport = TcpTransport::connect(addr).await.unwrap();
        transport
            .request(Agent::Primitive(Action::tell("x".into())))
            .await
    }

    #[tokio::test]
    async fn request_should_error_on_an_undecodable_reply() {
        // A well-framed payload whose reply tag is not a known variant.
        let result = request_against(frame(&[0xFF]).to_vec()).await;

        assert!(matches!(result, Err(ClientError::Protocol(_))));
    }

    #[tokio::test]
    async fn request_should_error_on_an_oversized_reply_frame() {
        let mut header = BytesMut::new();
        header.put_u32(cbach_core::protocol::frame::MAX_FRAME_LEN as u32 + 1);

        let result = request_against(header.to_vec()).await;

        assert!(matches!(result, Err(ClientError::Protocol(_))));
    }

    #[tokio::test]
    async fn request_should_return_the_resolving_of_a_successful_reply() {
        let mut bindings = Bindings::new();
        bindings.insert("c".into(), "namur".into());
        let resolving = AgentResolving::new(bindings);
        let reply = Reply::Resolved(resolving.clone());

        let result = request_against(frame(&reply.to_bytes()).to_vec()).await;

        assert_eq!(result.unwrap(), resolving);
    }

    #[tokio::test]
    async fn request_should_surface_a_service_failure_as_a_coordination_error() {
        let reply = Reply::Failed(CoordinationError::Timeout("ask(x)".into()));

        let result = request_against(frame(&reply.to_bytes()).to_vec()).await;

        assert!(matches!(
            result,
            Err(ClientError::Coordination(CoordinationError::Timeout(_)))
        ));
    }

    #[tokio::test]
    async fn request_should_surface_a_malformed_report_as_a_protocol_error() {
        let reply = Reply::Malformed("invalid action tag".into());

        let result = request_against(frame(&reply.to_bytes()).to_vec()).await;

        assert!(matches!(result, Err(ClientError::Protocol(_))));
    }

    #[tokio::test]
    async fn request_should_reassemble_a_reply_split_across_reads() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let framed = frame(&Reply::Resolved(AgentResolving::empty()).to_bytes());

        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 256];
            let _ = stream.read(&mut buffer).await;
            // Split mid-frame, with a pause, so one read cannot see it whole.
            stream.write_all(&framed[..3]).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            stream.write_all(&framed[3..]).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        });

        let mut transport = TcpTransport::connect(addr).await.unwrap();
        let result = transport
            .request(Agent::Primitive(Action::tell("x".into())))
            .await;

        assert_eq!(result.unwrap(), AgentResolving::empty());
    }
}
