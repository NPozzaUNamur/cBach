use tokio::net::TcpStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Duration;

use bytes::BytesMut;

use cbach_core::{
    model::{action::Action, agent::Agent, agent_resolving::AgentResolving, reply::Reply},
    protocol::{frame::{frame, take_frame}, from_bytes::FromBytes, to_bytes::ToBytes},
};
use cbach_engine::engine::create_engine;
use cbach_service::communication::socket_listener::{SocketListener, SocketListenerTrait};

async fn start_server() -> u16 {
    let temp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = temp.local_addr().unwrap();
    let port = addr.port();
    drop(temp);

    let bb = create_engine();
    let socket = SocketListener::new(bb, Some(addr));
    tokio::spawn(async move { socket.listen().await });

    tokio::time::sleep(Duration::from_millis(50)).await;
    port
}

async fn send_agent(stream: &mut TcpStream, agent: Agent) {
    stream.write_all(&frame(&agent.to_bytes())).await.unwrap();
}

// Read one framed reply, reassembling across reads if needed.
async fn recv_reply(stream: &mut TcpStream) -> Reply {
    let mut buffer = BytesMut::with_capacity(1024);
    loop {
        if let Some(payload) = take_frame(&mut buffer).unwrap() {
            return Reply::from_bytes(&payload).unwrap();
        }
        let n = stream.read_buf(&mut buffer).await.unwrap();
        assert_ne!(n, 0, "service closed the connection before replying");
    }
}

async fn recv_resolving(stream: &mut TcpStream) -> AgentResolving {
    match recv_reply(stream).await {
        Reply::Resolved(resolving) => resolving,
        other => panic!("expected a resolving, got {other}"),
    }
}

#[tokio::test]
async fn service_should_store_and_return_media_on_tell_agent() {
    let port = start_server().await;

    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", port)).await.unwrap();

    send_agent(&mut stream, Agent::Primitive(Action::tell("hello".into()))).await;
    let response = recv_resolving(&mut stream).await;

    // A tell binds no variable → empty resolving.
    assert_eq!(response, AgentResolving::empty());
}

#[tokio::test]
async fn service_should_match_a_structured_term_with_a_variable() {
    use cbach_core::model::term::{Leaf, Term};

    let port = start_server().await;
    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", port)).await.unwrap();

    // tell(person(alice, 30)) ; ask(person(?n, 30))  ⟶  {n -> alice}
    let person = |name: Leaf, age: Leaf| Term::new("person", vec![name, age]);
    let agent = Agent::Seq(
        Box::new(Agent::Primitive(Action::tell(person(Leaf::atom("alice"), Leaf::atom("30"))))),
        Box::new(Agent::Primitive(Action::ask(person(Leaf::var("n"), Leaf::atom("30"))))),
    );
    send_agent(&mut stream, agent).await;
    let response = recv_resolving(&mut stream).await;

    assert_eq!(response.get("n"), Some("alice"));
}

#[tokio::test]
async fn service_should_resolve_a_parallel_agent_with_no_variables_to_empty_bindings() {
    let port = start_server().await;

    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", port)).await.unwrap();

    // tell(a) || tell(b) — no variables → empty resolving.
    let agent = Agent::Par(
        Box::new(Agent::Primitive(Action::tell("a".into()))),
        Box::new(Agent::Primitive(Action::tell("b".into()))),
    );
    send_agent(&mut stream, agent).await;
    let response = recv_resolving(&mut stream).await;

    assert_eq!(response, AgentResolving::empty());
}
