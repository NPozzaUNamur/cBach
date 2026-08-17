use bytes::{Bytes, BytesMut};

use mockall::automock;
use tokio::io::{AsyncRead, AsyncWrite, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use cbach_core::{
    model::{agent::Agent, reply::Reply},
    protocol::{frame::{frame, take_frame}, from_bytes::FromBytes, to_bytes::ToBytes},
};
use cbach_engine::{
    engine::EngineTrait,
    evaluator::{AgentEvaluator, Evaluator},
};

use crate::model::error::ServiceError;


#[automock]
pub(crate) trait ConnectionTrait<B,S = TcpStream>
where
    B: EngineTrait + Sync + Send + 'static,
    S: AsyncRead + AsyncWrite + Unpin + 'static
{

    /// Create an instance of the structure with the attached implementation.
    ///
    /// # Arguments
    ///
    /// - `stream`: IO stream, communication channel where client send message.
    /// - `engine`: Target engine where action is performed.
    /// - `name`: The connection name.
    ///
    /// # Returns
    ///
    /// - `Self`: Instance of structure with the attached implementation.
    ///
    fn new(stream: S, engine: B, name: String) -> Self;

    /// Serve the connection until the peer closes it.
    ///
    /// # Returns
    ///
    /// - `Ok(())` when the peer closed the connection cleanly.
    ///
    /// # Errors
    ///
    /// [`ServiceError::ConnectionError`] on an IO failure, or
    /// [`ServiceError::InvalidMessage`] when the peer announces a frame larger
    /// than the protocol allows. A failing *agent* is not an error here — it is
    /// answered with a [`Reply`].
    ///
    fn run(self) -> impl Future<Output = Result<(), ServiceError>>;

    /// Read whatever bytes are available into the buffer.
    ///
    /// # Returns
    ///
    /// - `Result<usize, ServiceError>`: the number of bytes read; `0` means the
    ///   peer closed the connection.
    ///
    /// # Errors
    ///
    /// Raised when the stream read failed.
    ///
    fn read_more(&mut self) -> impl Future< Output = Result<usize, ServiceError>>;

    /// Take the next whole request out of the buffer, if it holds one.
    ///
    /// # Returns
    ///
    /// - `Ok(Some(payload))` for a complete frame, `Ok(None)` when more bytes are
    ///   needed.
    ///
    /// # Errors
    ///
    /// [`ServiceError::InvalidMessage`] when the declared frame length exceeds
    /// the protocol maximum — a violation, not a short read.
    ///
    fn next_request(&mut self) -> Result<Option<Bytes>, ServiceError>;

    /// Frame `reply` and write it to the stream.
    ///
    /// # Errors
    ///
    /// Raised when the stream write failed.
    ///
    fn write_reply(&mut self, reply: &Reply) -> impl Future< Output = Result<(), ServiceError>>;

    /// Decode one request payload and evaluate it on the engine.
    ///
    /// # Returns
    ///
    /// - `Reply`: the agent's bindings, its coordination failure, or a report
    ///   that the payload was not a decodable agent. Never fails: everything a
    ///   client did wrong travels back as a reply.
    ///
    fn handle(&self, payload: &[u8]) -> impl Future< Output = Reply>;

}


/// A representation of a TCP connection.
///
/// ### Fields
///
/// - `stream`: TCP communication channel
/// - `engine`: The engine on which apply received action
/// - `buffer`: Byte buffer accumulating incoming frames
/// - `name`: Connection name
///
pub(crate) struct Connection<B,S = TcpStream>
where
    B: EngineTrait + Sync + Send + 'static,
    S: AsyncRead + AsyncWrite + Unpin + 'static
{
    stream: S,
    engine: B,
    buffer: BytesMut,
    name: String,
}


impl<B, S> ConnectionTrait<B, S> for Connection<B, S>
where
    B: EngineTrait + Sync + Send + 'static,
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static
{

    fn new(stream: S, engine: B, name: String) -> Self {
        Self {stream, engine, buffer: BytesMut::with_capacity(1024),  name}
    }

    async fn run(mut self) -> Result<(), ServiceError> {
        println!("[{}] New connection",&self.name);
        loop {
            // One read may carry several whole requests, or part of one: drain
            // everything already complete before asking the socket for more.
            while let Some(payload) = self.next_request()? {
                let reply = self.handle(&payload).await;
                self.write_reply(&reply).await?;
            }
            if self.read_more().await? == 0 {
                break;
            }
        }
        println!("[{}] Connection dead",&self.name);
        Ok(())
    }

    async fn read_more(&mut self) -> Result<usize, ServiceError> {
        self.stream.read_buf(&mut self.buffer).await.map_err(|e| ServiceError::ConnectionError(format!("Failed to read from socket: {}", e)))
    }

    fn next_request(&mut self) -> Result<Option<Bytes>, ServiceError> {
        take_frame(&mut self.buffer).map_err(ServiceError::InvalidMessage)
    }

    async fn write_reply(&mut self, reply: &Reply) -> Result<(), ServiceError> {
        self.stream.write_all(&frame(&reply.to_bytes())).await.map_err(|e| ServiceError::ConnectionError(format!("Failed to write to socket: {}", e)))
    }

    async fn handle(&self, payload: &[u8]) -> Reply {
        let agent = match Agent::from_bytes(payload) {
            Ok(agent) => agent,
            // A request we cannot decode is reported, not fatal: the connection
            // keeps serving the agents that follow it.
            Err(error) => return Reply::Malformed(error.into_boxed_str()),
        };
        println!("[{}] Received agent: {:?}", &self.name, agent);
        // The evaluator reduces the agent over a clone of the shared engine; a
        // coordination failure becomes the reply's error channel.
        match Evaluator::new(self.engine.clone()).evaluate(agent).await {
            Ok(resolving) => Reply::Resolved(resolving),
            Err(error) => Reply::Failed(error),
        }
    }
}

// ===============
// |    TESTS    |
// ===============

#[cfg(test)]
mod tests {
    use super::*;

    use bytes::{Bytes, BufMut};
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};

    use cbach_core::model::{action::Action, agent_resolving::AgentResolving, coordination_error::CoordinationError};
    use cbach_core::protocol::frame::MAX_FRAME_LEN;
    use cbach_engine::engine::MockEngineTrait;

    // Build a connection over `stream`, backed by `engine`.
    fn make_connection(stream: DuplexStream, engine: MockEngineTrait) -> Connection<MockEngineTrait, DuplexStream> {
        Connection {
            stream,
            engine,
            buffer: BytesMut::with_capacity(1024),
            name: "test".to_string(),
        }
    }

    // An engine clone that answers every primitive by echoing its media.
    fn echoing_engine() -> MockEngineTrait {
        let mut engine = MockEngineTrait::default();
        engine.expect_send_action().returning(|action: Action| {
            let media = action.media;
            Box::pin(async move { Ok(media) })
        });
        engine
    }

    // `handle` evaluates over a clone of the engine, so the outer mock must
    // hand out an echoing clone.
    fn echoing_connection(stream: DuplexStream) -> Connection<MockEngineTrait, DuplexStream> {
        let mut engine = MockEngineTrait::default();
        engine.expect_clone().returning(echoing_engine);
        make_connection(stream, engine)
    }

    // An engine whose every action fails, to drive the error channel.
    fn failing_connection(stream: DuplexStream) -> Connection<MockEngineTrait, DuplexStream> {
        let mut engine = MockEngineTrait::default();
        engine.expect_clone().returning(|| {
            let mut clone = MockEngineTrait::default();
            clone.expect_send_action().returning(|_action: Action| {
                Box::pin(async move { Err(CoordinationError::UnspecifiedError("test error".into())) })
            });
            clone
        });
        make_connection(stream, engine)
    }

    // Wire bytes for `tell(token)` as a primitive agent, unframed.
    fn tell_agent_bytes(token: &str) -> Bytes {
        Agent::Primitive(Action::tell(token.into())).to_bytes()
    }

    // Read one framed reply from the client end of a duplex pair. The buffer is
    // owned by the caller: one read may carry several replies, and the leftovers
    // must survive until the next call — exactly what a real client does.
    async fn read_reply(client: &mut DuplexStream, buffer: &mut BytesMut) -> Reply {
        loop {
            if let Some(payload) = take_frame(buffer).unwrap() {
                return Reply::from_bytes(&payload).unwrap();
            }
            let n = client.read_buf(buffer).await.unwrap();
            assert_ne!(n, 0, "stream closed before a whole reply arrived");
        }
    }

    // --- handle ---

    #[tokio::test]
    async fn handle_should_resolve_a_primitive_agent() {
        let (_, server) = duplex(1024);
        let conn = echoing_connection(server);

        let reply = conn.handle(&tell_agent_bytes("token")).await;

        // No variables → empty bindings.
        assert_eq!(reply, Reply::Resolved(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn handle_should_resolve_a_composed_agent() {
        // tell(a) ; tell(b) || tell(c) — no variables → empty bindings.
        let (_, server) = duplex(1024);
        let conn = echoing_connection(server);

        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::tell("a".into()))),
            Box::new(Agent::Par(
                Box::new(Agent::Primitive(Action::tell("b".into()))),
                Box::new(Agent::Primitive(Action::tell("c".into()))),
            )),
        );

        let reply = conn.handle(&agent.to_bytes()).await;

        assert_eq!(reply, Reply::Resolved(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn handle_should_report_a_coordination_failure_on_the_error_channel() {
        let (_, server) = duplex(1024);
        let conn = failing_connection(server);

        let reply = conn.handle(&tell_agent_bytes("token")).await;

        assert_eq!(
            reply,
            Reply::Failed(CoordinationError::UnspecifiedError("test error".into()))
        );
    }

    #[tokio::test]
    async fn handle_should_report_undecodable_bytes_as_malformed() {
        let (_, server) = duplex(1024);
        // A bad node tag fails to decode before any engine interaction.
        let conn = make_connection(server, MockEngineTrait::default());

        let reply = conn.handle(&[0xFF, 0xFE, 0x00]).await;

        assert!(matches!(reply, Reply::Malformed(_)));
    }

    // --- next_request ---

    #[tokio::test]
    async fn next_request_should_return_the_payload_of_a_complete_frame() {
        let (_, server) = duplex(1024);
        let mut conn = make_connection(server, MockEngineTrait::default());
        let agent = tell_agent_bytes("payload");

        conn.buffer.put_slice(&frame(&agent));

        assert_eq!(conn.next_request().unwrap().as_deref(), Some(&agent[..]));
    }

    #[tokio::test]
    async fn next_request_should_return_none_until_a_whole_frame_arrives() {
        let (_, server) = duplex(1024);
        let mut conn = make_connection(server, MockEngineTrait::default());
        let framed = frame(&tell_agent_bytes("payload"));

        conn.buffer.put_slice(&framed[..5]);
        assert_eq!(conn.next_request().unwrap(), None);

        conn.buffer.put_slice(&framed[5..]);
        assert!(conn.next_request().unwrap().is_some());
    }

    #[tokio::test]
    async fn next_request_should_reject_an_oversized_frame() {
        let (_, server) = duplex(1024);
        let mut conn = make_connection(server, MockEngineTrait::default());

        conn.buffer.put_u32(MAX_FRAME_LEN as u32 + 1);

        assert!(matches!(conn.next_request(), Err(ServiceError::InvalidMessage(_))));
    }

    // --- read_more ---

    #[tokio::test]
    async fn read_more_should_fill_buffer_with_stream_data() {
        let (mut client, server) = duplex(1024);
        let mut conn = make_connection(server, MockEngineTrait::default());

        let data = b"hello world";
        client.write_all(data).await.unwrap();

        let n = conn.read_more().await.unwrap();

        assert_eq!(n, data.len());
        assert_eq!(&conn.buffer[..], data);
    }

    #[tokio::test]
    async fn read_more_should_return_zero_when_stream_is_closed() {
        let (client, server) = duplex(1024);
        let mut conn = make_connection(server, MockEngineTrait::default());
        drop(client);

        let n = conn.read_more().await.unwrap();

        assert_eq!(n, 0);
    }

    // --- write_reply ---

    #[tokio::test]
    async fn write_reply_should_send_a_framed_reply() {
        let (mut client, server) = duplex(1024);
        let mut conn = make_connection(server, MockEngineTrait::default());
        let reply = Reply::Failed(CoordinationError::Timeout("ask(x)".into()));

        conn.write_reply(&reply).await.unwrap();

        let mut buffer = BytesMut::with_capacity(1024);
        assert_eq!(read_reply(&mut client, &mut buffer).await, reply);
    }

    // --- run ---

    #[tokio::test]
    async fn run_should_close_gracefully_when_stream_is_closed() {
        let (client, server) = duplex(1024);
        drop(client);

        let conn = make_connection(server, MockEngineTrait::default());
        let result = conn.run().await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn run_should_serve_two_requests_on_one_connection() {
        let (mut client, server) = duplex(1024);

        let client_handle = tokio::spawn(async move {
            let mut buffer = BytesMut::with_capacity(1024);
            client.write_all(&frame(&tell_agent_bytes("first"))).await.unwrap();
            let first = read_reply(&mut client, &mut buffer).await;
            client.write_all(&frame(&tell_agent_bytes("second"))).await.unwrap();
            let second = read_reply(&mut client, &mut buffer).await;
            drop(client);
            (first, second)
        });

        let result = echoing_connection(server).run().await;

        assert!(result.is_ok());
        let (first, second) = client_handle.await.unwrap();
        assert_eq!(first, Reply::Resolved(AgentResolving::empty()));
        assert_eq!(second, Reply::Resolved(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn run_should_serve_two_requests_arriving_in_one_read() {
        let (mut client, server) = duplex(1024);

        let client_handle = tokio::spawn(async move {
            // Both frames in a single write: the reader must split them itself.
            let mut both = BytesMut::new();
            both.put_slice(&frame(&tell_agent_bytes("first")));
            both.put_slice(&frame(&tell_agent_bytes("second")));
            client.write_all(&both).await.unwrap();

            let mut buffer = BytesMut::with_capacity(1024);
            let first = read_reply(&mut client, &mut buffer).await;
            let second = read_reply(&mut client, &mut buffer).await;
            drop(client);
            (first, second)
        });

        let result = echoing_connection(server).run().await;

        assert!(result.is_ok());
        let (first, second) = client_handle.await.unwrap();
        assert_eq!(first, Reply::Resolved(AgentResolving::empty()));
        assert_eq!(second, Reply::Resolved(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn run_should_not_close_the_connection_when_an_agent_fails() {
        let (mut client, server) = duplex(1024);

        let client_handle = tokio::spawn(async move {
            let mut buffer = BytesMut::with_capacity(1024);
            client.write_all(&frame(&tell_agent_bytes("doomed"))).await.unwrap();
            let failure = read_reply(&mut client, &mut buffer).await;
            // The connection is still usable after a failure.
            client.write_all(&frame(&tell_agent_bytes("next"))).await.unwrap();
            let after = read_reply(&mut client, &mut buffer).await;
            drop(client);
            (failure, after)
        });

        let result = failing_connection(server).run().await;

        assert!(result.is_ok(), "a failing agent must not end the connection");
        let (failure, after) = client_handle.await.unwrap();
        assert_eq!(
            failure,
            Reply::Failed(CoordinationError::UnspecifiedError("test error".into()))
        );
        assert!(matches!(after, Reply::Failed(_)), "the connection kept serving");
    }

    #[tokio::test]
    async fn run_should_not_close_the_connection_when_a_request_is_malformed() {
        let (mut client, server) = duplex(1024);

        let client_handle = tokio::spawn(async move {
            let mut buffer = BytesMut::with_capacity(1024);
            client.write_all(&frame(&[0xFF, 0xFE, 0x00])).await.unwrap();
            let malformed = read_reply(&mut client, &mut buffer).await;
            client.write_all(&frame(&tell_agent_bytes("next"))).await.unwrap();
            let after = read_reply(&mut client, &mut buffer).await;
            drop(client);
            (malformed, after)
        });

        let result = echoing_connection(server).run().await;

        assert!(result.is_ok(), "an undecodable request must not end the connection");
        let (malformed, after) = client_handle.await.unwrap();
        assert!(matches!(malformed, Reply::Malformed(_)));
        assert_eq!(after, Reply::Resolved(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn run_should_fail_on_an_oversized_frame() {
        let (mut client, server) = duplex(1024);

        tokio::spawn(async move {
            let mut header = BytesMut::new();
            header.put_u32(MAX_FRAME_LEN as u32 + 1);
            client.write_all(&header).await.unwrap();
            // Hold the stream open so the failure comes from the length, not EOF.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        });

        let result = echoing_connection(server).run().await;

        assert!(matches!(result.unwrap_err(), ServiceError::InvalidMessage(_)));
    }
}
