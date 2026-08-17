//! End-to-end tests of inter-service distributivity: a **child** service, a
//! **parent** service, and a `cbach-bridge` between them — all three in-process,
//! over real sockets.
//!
//! These are the tests that justify the step-6 design claim: neither service is
//! modified, neither knows the other exists, and distribution is produced purely
//! by running a third coordination client.

use std::net::SocketAddr;

use cbach_core::model::{
    action::{Action, Primitive},
    agent::Agent,
    coordination_error::CoordinationError,
    term::{Leaf, Term},
    time::TimeSpec,
};
use cbach_bridge::bridge::Bridge;
use cbach_bridge::config::{BridgeConfig, RawConfig};
use cbach_client_kit::testing::{reserve_port, start_service, start_service_on};
use cbach_rs::{Client, ClientError};

/// The local blackboard the bridge drains.
const OUTBOX: &str = "outbox";
/// The parent blackboard the bridge writes to.
const WARD: &str = "ward";
/// How long a test waits for a term to make the trip.
const ARRIVAL: u64 = 3_000;
/// How long a test waits before concluding a term is *not* coming.
const ABSENCE: u64 = 300;

// Start a bridge forwarding `signatures` from `local` to `parent`.
fn start_bridge(local: SocketAddr, parent: SocketAddr, signatures: &str) {
    let config = BridgeConfig::parse(RawConfig {
        local: Some(local.to_string()),
        parent: Some(parent.to_string()),
        forward: Some(signatures.to_string()),
        outbox: Some(OUTBOX.to_string()),
        target: Some(WARD.to_string()),
        ..RawConfig::default()
    })
    .unwrap();

    tokio::spawn(Bridge::new(config).run());
}

// A single primitive on one blackboard, optionally timed.
fn primitive(
    primitive: Primitive,
    media: Term,
    blackboard: &str,
    timeout_ms: Option<u64>,
) -> Agent {
    Agent::Primitive(Action {
        primitive,
        media,
        location: Some(Leaf::atom(blackboard)),
        timing: timeout_ms.map(TimeSpec::millis),
        multiplicity: 1,
    })
}

// `mean(patient, value)`.
fn mean(patient: &str, value: &str) -> Term {
    Term::new("mean", vec![Leaf::atom(patient), Leaf::atom(value)])
}

// The all-variable template for `mean/2`.
fn mean_template() -> Term {
    Term::new("mean", vec![Leaf::var("p"), Leaf::var("v")])
}

#[tokio::test]
async fn bridge_should_carry_a_term_from_the_outbox_to_the_parent() {
    let child = start_service().await;
    let parent = start_service().await;
    start_bridge(child, parent, "mean/2");

    // The gateway publishes a summary to its outbox…
    Client::with_addr(child)
        .run(primitive(Primitive::Tell, mean("bed7", "72"), OUTBOX, None))
        .await
        .unwrap();

    // …and it turns up on the parent's ward blackboard, fields intact.
    let resolving = Client::with_addr(parent)
        .run(primitive(Primitive::Ask, mean_template(), WARD, Some(ARRIVAL)))
        .await
        .unwrap();

    assert_eq!(resolving.get("p"), Some("bed7"));
    assert_eq!(resolving.get("v"), Some("72"));
}

#[tokio::test]
async fn bridge_should_flush_the_outbox_after_forwarding() {
    let child = start_service().await;
    let parent = start_service().await;
    start_bridge(child, parent, "mean/2");

    Client::with_addr(child)
        .run(primitive(Primitive::Tell, mean("bed7", "72"), OUTBOX, None))
        .await
        .unwrap();

    // Wait for the arrival, which is what makes the local flush observable.
    Client::with_addr(parent)
        .run(primitive(Primitive::Ask, mean_template(), WARD, Some(ARRIVAL)))
        .await
        .unwrap();

    // `nask` succeeds only once the outbox no longer holds the term: summarise
    // *and flush*, so the raw datum does not accumulate on the gateway.
    let flushed = Client::with_addr(child)
        .run(primitive(Primitive::Nask, mean_template(), OUTBOX, Some(ARRIVAL)))
        .await;

    assert!(flushed.is_ok(), "the forwarded term must be consumed locally");
}

#[tokio::test]
async fn bridge_should_forward_several_signatures_independently() {
    let child = start_service().await;
    let parent = start_service().await;
    start_bridge(child, parent, "mean/2,alarm/1");

    let client = Client::with_addr(child);
    let alarm = Term::new("alarm", vec![Leaf::atom("bed7")]);
    client
        .run(primitive(Primitive::Tell, alarm.clone(), OUTBOX, None))
        .await
        .unwrap();
    client
        .run(primitive(Primitive::Tell, mean("bed3", "68"), OUTBOX, None))
        .await
        .unwrap();

    let parent_client = Client::with_addr(parent);
    assert!(
        parent_client
            .run(primitive(Primitive::Ask, alarm, WARD, Some(ARRIVAL)))
            .await
            .is_ok(),
        "the alarm path must not wait on the aggregation path"
    );
    assert!(
        parent_client
            .run(primitive(Primitive::Ask, mean_template(), WARD, Some(ARRIVAL)))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn bridge_should_not_forward_an_unlisted_signature() {
    let child = start_service().await;
    let parent = start_service().await;
    start_bridge(child, parent, "mean/2");

    let raw = Term::new("heartbeat", vec![Leaf::atom("bed7"), Leaf::atom("71")]);
    Client::with_addr(child)
        .run(primitive(Primitive::Tell, raw.clone(), OUTBOX, None))
        .await
        .unwrap();

    // The raw stream stays on the floor: nothing but the configured signatures
    // crosses the link.
    let result = Client::with_addr(parent)
        .run(primitive(Primitive::Ask, raw.clone(), WARD, Some(ABSENCE)))
        .await;

    assert!(
        matches!(result, Err(ClientError::Coordination(CoordinationError::Timeout(_)))),
        "an unlisted signature must not reach the parent, got {result:?}"
    );

    // …and it is left untouched locally, not silently consumed.
    assert!(
        Client::with_addr(child)
            .run(primitive(Primitive::Ask, raw, OUTBOX, Some(ABSENCE)))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn bridge_should_deliver_once_an_unreachable_parent_comes_back() {
    let child = start_service().await;
    // Reserved but not yet served: the parent is down when the bridge starts.
    let parent = reserve_port().await;
    start_bridge(child, parent, "mean/2");

    // The producer is never blocked by the dead link — its `tell` succeeds now.
    Client::with_addr(child)
        .run(primitive(Primitive::Tell, mean("bed7", "72"), OUTBOX, None))
        .await
        .unwrap();

    // The term waits on the outbox rather than being dropped or failing fast.
    assert!(
        Client::with_addr(child)
            .run(primitive(Primitive::Ask, mean_template(), OUTBOX, Some(ABSENCE)))
            .await
            .is_ok(),
        "an undeliverable term must wait on the outbox"
    );

    start_service_on(parent).await;

    // Once the parent exists, the bridge's retry loop delivers without help.
    let resolving = Client::with_addr(parent)
        .run(primitive(Primitive::Ask, mean_template(), WARD, Some(ARRIVAL)))
        .await
        .unwrap();

    assert_eq!(resolving.get("p"), Some("bed7"));
}

#[tokio::test]
async fn bridge_should_keep_running_when_a_term_is_forwarded_twice() {
    let child = start_service().await;
    let parent = start_service().await;
    start_bridge(child, parent, "mean/2");

    let client = Client::with_addr(child);
    for _ in 0..2 {
        client
            .run(primitive(Primitive::Tell, mean("bed7", "72"), OUTBOX, None))
            .await
            .unwrap();
    }

    // Both occurrences cross: multiplicity is preserved, so a duplicate is
    // visible on the parent rather than being silently collapsed.
    let parent_client = Client::with_addr(parent);
    let both = Agent::Primitive(Action {
        primitive: Primitive::Ask,
        media: mean("bed7", "72"),
        location: Some(Leaf::atom(WARD)),
        timing: Some(TimeSpec::millis(ARRIVAL)),
        multiplicity: 2,
    });

    assert!(parent_client.run(both).await.is_ok());
}
