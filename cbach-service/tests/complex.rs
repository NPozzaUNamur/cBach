use tokio::net::TcpStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Duration;

use bytes::BytesMut;

use cbach_core::{
    model::{action::Action, agent::Agent, agent_resolving::AgentResolving, reply::Reply, term::{Leaf, Term}},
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

// Each primitive is sent as a single-primitive agent.
async fn send_action(stream: &mut TcpStream, action: Action) {
    stream.write_all(&frame(&Agent::Primitive(action).to_bytes())).await.unwrap();
}

// Read a primitive agent's resolving (its variable bindings), reassembling the
// framed reply across reads if needed.
async fn recv_resolving(stream: &mut TcpStream) -> AgentResolving {
    let mut buffer = BytesMut::with_capacity(1024);
    loop {
        if let Some(payload) = take_frame(&mut buffer).unwrap() {
            return match Reply::from_bytes(&payload).unwrap() {
                Reply::Resolved(resolving) => resolving,
                other => panic!("expected a resolving, got {other}"),
            };
        }
        let n = stream.read_buf(&mut buffer).await.unwrap();
        assert_ne!(n, 0, "service closed the connection before replying");
    }
}

// item(token) — a stored tuple; item(?x) — the template that binds `x`.
fn item_token() -> Term {
    Term::new("item", vec![Leaf::atom("token")])
}
fn item_template() -> Term {
    Term::new("item", vec![Leaf::var("x")])
}

/// Complex scenario: five clients exercise the full BACH coordination cycle
/// across a shared tuple space, with a variable template so the ask/get
/// primitives observe the bound value.
///
/// 1. Nask  — confirms no `item` is present before anything is stored.
/// 2. Ask   — issued while no `item` exists; the connection suspends inside the
///            blackboard waiting for a producer.
/// 3. Tell  — a second client stores `item(token)`; the blackboard wakes the
///            suspended Ask, which binds `x -> token`.
/// 4. Get   — a third client consumes the item, binding `x -> token`.
/// 5. Nask  — confirms no `item` remains after consumption.
#[tokio::test]
async fn service_should_coordinate_tuple_space_operations_across_multiple_clients() {
    let port = start_server().await;
    let addr = format!("127.0.0.1:{}", port);

    // 1. Nask: no `item` yet — should succeed immediately (binds nothing).
    let mut nask_client = TcpStream::connect(&addr).await.unwrap();
    send_action(&mut nask_client, Action::nask(item_template())).await;
    assert_eq!(recv_resolving(&mut nask_client).await, AgentResolving::empty());

    // 2. Ask: no `item` yet — this connection suspends until a Tell arrives.
    let mut ask_client = TcpStream::connect(&addr).await.unwrap();
    send_action(&mut ask_client, Action::ask(item_template())).await;

    // Give the Ask time to reach the server and enter suspension.
    tokio::time::sleep(Duration::from_millis(50)).await;

    // 3. Tell: stores item(token) and wakes the suspended Ask.
    let mut tell_client = TcpStream::connect(&addr).await.unwrap();
    send_action(&mut tell_client, Action::tell(item_token())).await;

    let tell_response = recv_resolving(&mut tell_client).await;
    let ask_response = recv_resolving(&mut ask_client).await;
    assert_eq!(tell_response, AgentResolving::empty());
    assert_eq!(ask_response.get("x"), Some("token"));

    // 4. Get: consumes the item, binding x -> token.
    let mut get_client = TcpStream::connect(&addr).await.unwrap();
    send_action(&mut get_client, Action::get(item_template())).await;
    assert_eq!(recv_resolving(&mut get_client).await.get("x"), Some("token"));

    // 5. Nask: the item was consumed — absence confirmed again.
    let mut nask_client2 = TcpStream::connect(&addr).await.unwrap();
    send_action(&mut nask_client2, Action::nask(item_template())).await;
    assert_eq!(recv_resolving(&mut nask_client2).await, AgentResolving::empty());
}
