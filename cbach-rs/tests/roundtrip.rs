//! End-to-end tests: a `cbach-rs` client against a real `cbach-service`.

use std::net::SocketAddr;
use std::time::Duration;

use cbach_core::model::agent_resolving::AgentResolving;
use cbach_engine::engine::create_engine;
use cbach_service::communication::socket_listener::{SocketListener, SocketListenerTrait};

use cbach_rs::blocking::BlockingClient;
use cbach_rs::builder::{ask, compound, field, tell, var, AgentExt};
use cbach_rs::{bach, Client, ClientConfig};

// Bind an ephemeral port, start a service on it, and return its address.
async fn start_server() -> SocketAddr {
    let temp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = temp.local_addr().unwrap();
    drop(temp);

    let socket = SocketListener::new(create_engine(), Some(addr));
    tokio::spawn(async move { socket.listen().await });

    tokio::time::sleep(Duration::from_millis(50)).await;
    addr
}

#[tokio::test]
async fn client_should_run_a_primitive_agent() {
    let client = Client::with_addr(start_server().await);
    // No variables, so the run resolves to the empty bindings.
    let resolving = client.run(tell("hello")).await.unwrap();
    assert_eq!(resolving, AgentResolving::empty());
}

#[tokio::test]
async fn client_should_bind_a_variable_across_a_sequence() {
    let client = Client::with_addr(start_server().await);
    // tell(city(namur)) ; ask(city(?c))  ⟶  {c -> namur}
    let agent = tell(compound("city", vec![field("namur")]))
        .seq(ask(compound("city", vec![var("c")])));
    let resolving = client.run(agent).await.unwrap();
    assert_eq!(resolving.get("c"), Some("namur"));
}

#[tokio::test]
async fn client_should_run_a_parallel_agent_via_the_macro() {
    let client = Client::with_addr(start_server().await);
    // No variables, so the parallel run resolves to the empty bindings.
    let resolving = client.run(bach!(tell(a) || tell(b))).await.unwrap();
    assert_eq!(resolving, AgentResolving::empty());
}

#[tokio::test]
async fn macro_should_honour_operator_precedence() {
    // tell(a) ; tell(b) || tell(c) parses as Par(Seq(a, b), c); no variables.
    let client = Client::with_addr(start_server().await);
    let resolving = client.run(bach!(tell(a) ; tell(b) || tell(c))).await.unwrap();
    assert_eq!(resolving, AgentResolving::empty());
}

#[tokio::test]
async fn run_str_should_parse_and_run_a_join() {
    let client = Client::with_addr(start_server().await);
    // tell(city(namur)) ; ask(city(?c))  ⟶  {c -> namur}
    let resolving = client.run_str("tell(city(namur));ask(city(?c))").await.unwrap();
    assert_eq!(resolving.get("c"), Some("namur"));
}

#[test]
fn blocking_client_should_run_an_agent() {
    // The service runs on its own multi-thread runtime, kept alive by `rt`.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let addr = rt.block_on(start_server());

    let client = BlockingClient::new(ClientConfig { addr }).unwrap();
    let resolving = client.run(tell("b")).unwrap();
    assert_eq!(resolving, AgentResolving::empty());
}
