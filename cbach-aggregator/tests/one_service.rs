//! End-to-end tests of aggregate-and-flush against a **real** service,
//! in-process and over a real socket.
//!
//! These are the tests that justify the design claim: a job is installed,
//! confirmed and cancelled using nothing but `tell`, `ask` and `get`, and the
//! aggregator itself is an ordinary client the service knows nothing about.
//!
//! `aggregator_should_stop_once_its_registration_is_taken` is the important one.
//! It exercises a **suspended `nask` woken across the wire by another client** —
//! a path the engine tests cover in-process, but which nothing in this workspace
//! exercised over a socket before.

use std::net::SocketAddr;
use std::time::Duration;

use cbach_aggregator::aggregator::Aggregator;
use cbach_aggregator::config::{AggregatorConfig, RawConfig};
use cbach_client_kit::testing::start_service;
use cbach_core::model::{
    action::{Action, Primitive},
    agent::Agent,
    coordination_error::CoordinationError,
    term::{Leaf, Term},
    time::TimeSpec,
};
use cbach_rs::{Client, ClientError};

/// Blackboard directives arrive on.
const CONTROL: &str = "control";
/// Blackboard raw samples arrive on.
const SOURCE: &str = "hr_in";
/// Blackboard aggregates are told to.
const SINK: &str = "outbox";
/// The test window, in seconds. Short, so a test is not a coffee break.
const WINDOW: &str = "1";
/// How long a test waits for something to happen.
const ARRIVAL: u64 = 5_000;
/// How long a test waits before concluding something is *not* happening.
const ABSENCE: u64 = 2_500;

// Start an aggregator against `service`, on the default control blackboard.
fn start_aggregator(service: SocketAddr, capacity: &str) {
    let config = AggregatorConfig::parse(RawConfig {
        service: Some(service.to_string()),
        control: Some(CONTROL.to_string()),
        jobs: Some(capacity.to_string()),
    })
    .unwrap();

    tokio::spawn(Aggregator::new(config).run());
}

// A single primitive on one blackboard, optionally timed.
fn primitive(primitive: Primitive, media: Term, blackboard: &str, timeout_ms: Option<u64>) -> Agent {
    Agent::Primitive(Action {
        primitive,
        media,
        location: Some(Leaf::atom(blackboard)),
        timing: timeout_ms.map(TimeSpec::millis),
        multiplicity: 1,
    })
}

// `new(id, hr_in, "hr(?p,?v)", outbox, target_pattern, operation, v, WINDOW)`.
fn directive(id: &str, operation: &str, target_pattern: &str) -> Term {
    Term::new(
        "new",
        vec![
            Leaf::atom(id),
            Leaf::atom(SOURCE),
            Leaf::atom("hr(?p,?v)"),
            Leaf::atom(SINK),
            Leaf::atom(target_pattern),
            Leaf::atom(operation),
            Leaf::atom("v"),
            Leaf::atom(WINDOW),
        ],
    )
}

fn added(id: &str) -> Term {
    Term::new("added", vec![Leaf::atom(id)])
}

fn hr(patient: &str, value: &str) -> Term {
    Term::new("hr", vec![Leaf::atom(patient), Leaf::atom(value)])
}

// The all-variable template for `mean/2`.
fn mean_template() -> Term {
    Term::new("mean", vec![Leaf::var("p"), Leaf::var("v")])
}

// Install a job and wait for its acknowledgement.
async fn install(client: &Client, id: &str, operation: &str, target_pattern: &str) {
    client
        .run(primitive(Primitive::Tell, directive(id, operation, target_pattern), CONTROL, None))
        .await
        .expect("the directive is told");

    client
        .run(primitive(Primitive::Ask, added(id), CONTROL, Some(ARRIVAL)))
        .await
        .expect("the job is acknowledged");
}

#[tokio::test]
async fn aggregator_should_confirm_a_directive_with_added() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);

    client
        .run(primitive(Primitive::Tell, directive("job7", "mean", "mean(?p,?v)"), CONTROL, None))
        .await
        .unwrap();

    let confirmed = client
        .run(primitive(Primitive::Ask, added("job7"), CONTROL, Some(ARRIVAL)))
        .await;

    assert!(confirmed.is_ok(), "a valid directive must be acknowledged");
}

#[tokio::test]
async fn aggregator_should_reject_a_malformed_directive_with_a_reason() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);

    // `median` is not an operation the aggregator knows.
    client
        .run(primitive(Primitive::Tell, directive("job7", "median", "mean(?p,?v)"), CONTROL, None))
        .await
        .unwrap();

    let refusal = client
        .run(primitive(
            Primitive::Ask,
            Term::new("rejected", vec![Leaf::atom("job7"), Leaf::var("why")]),
            CONTROL,
            Some(ARRIVAL),
        ))
        .await
        .expect("a refused directive must be answered, not silently dropped");

    assert!(
        refusal.get("why").unwrap().contains("median"),
        "the reason must name the problem, got {refusal}"
    );
}

#[tokio::test]
async fn aggregator_should_not_acknowledge_a_rejected_directive() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);

    client
        .run(primitive(Primitive::Tell, directive("job7", "median", "mean(?p,?v)"), CONTROL, None))
        .await
        .unwrap();

    let confirmed = client
        .run(primitive(Primitive::Ask, added("job7"), CONTROL, Some(ABSENCE)))
        .await;

    assert!(
        matches!(confirmed, Err(ClientError::Coordination(CoordinationError::Timeout(_)))),
        "a refused directive must never be acknowledged, got {confirmed:?}"
    );
}

#[tokio::test]
async fn aggregator_should_emit_the_mean_of_a_window_per_group_key() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;

    for (patient, value) in [("bed7", "70"), ("bed7", "72"), ("bed3", "80")] {
        client
            .run(primitive(Primitive::Tell, hr(patient, value), SOURCE, None))
            .await
            .unwrap();
    }

    // One aggregate per patient, not one per sample.
    let first = client
        .run(primitive(Primitive::Ask, Term::new("mean", vec![Leaf::atom("bed7"), Leaf::var("v")]), SINK, Some(ARRIVAL)))
        .await
        .expect("bed7's mean must arrive");
    assert_eq!(first.get("v"), Some("71"), "the mean of 70 and 72");

    let second = client
        .run(primitive(Primitive::Ask, Term::new("mean", vec![Leaf::atom("bed3"), Leaf::var("v")]), SINK, Some(ARRIVAL)))
        .await
        .expect("bed3's mean must arrive");
    assert_eq!(second.get("v"), Some("80"));
}

#[tokio::test]
async fn aggregator_should_consume_the_samples_it_aggregated() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;

    client.run(primitive(Primitive::Tell, hr("bed7", "70"), SOURCE, None)).await.unwrap();

    // Wait for the summary, which is what makes the flush observable.
    client
        .run(primitive(Primitive::Ask, mean_template(), SINK, Some(ARRIVAL)))
        .await
        .unwrap();

    // `nask` succeeds only once no raw sample remains: summarise *and flush*, so
    // the stream does not accumulate on the node.
    let flushed = client
        .run(primitive(
            Primitive::Nask,
            Term::new("hr", vec![Leaf::var("p"), Leaf::var("v")]),
            SOURCE,
            Some(ARRIVAL),
        ))
        .await;

    assert!(flushed.is_ok(), "the aggregated samples must be gone from the source");
}

#[tokio::test]
async fn aggregator_should_emit_nothing_for_a_silent_window() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;

    // No samples at all — several windows pass and nothing is emitted.
    let emitted = client
        .run(primitive(Primitive::Ask, mean_template(), SINK, Some(ABSENCE)))
        .await;

    assert!(
        matches!(emitted, Err(ClientError::Coordination(CoordinationError::Timeout(_)))),
        "a silent window must be silent, not a zero, got {emitted:?}"
    );
}

#[tokio::test]
async fn aggregator_should_stop_once_its_registration_is_taken() {
    // The cancellation path: the aggregator's parked `nask(added(job7))` is woken
    // by ANOTHER client's `get` of the same term, over the wire. Nothing else in
    // the workspace exercises a cross-client nask wake-up.
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;

    // Consuming the acknowledgement *is* the cancellation.
    client
        .run(primitive(Primitive::Get, added("job7"), CONTROL, Some(ARRIVAL)))
        .await
        .expect("the registration is the cancellation handle");

    // Give the woken job time to tear down before producing anything.
    tokio::time::sleep(Duration::from_millis(300)).await;
    client.run(primitive(Primitive::Tell, hr("bed7", "70"), SOURCE, None)).await.unwrap();

    let emitted = client
        .run(primitive(Primitive::Ask, mean_template(), SINK, Some(ABSENCE)))
        .await;

    assert!(
        matches!(emitted, Err(ClientError::Coordination(CoordinationError::Timeout(_)))),
        "a cancelled job must stop aggregating, got {emitted:?}"
    );
}

#[tokio::test]
async fn a_cancelled_job_should_consume_at_most_one_further_sample() {
    // A known and deliberate limitation, pinned here so it cannot regress
    // silently. When a job is cancelled its consumer task is aborted and its
    // connection closed — but the `get` it had already parked lives on in the
    // SERVICE, which cannot observe a disconnect while a primitive is suspended.
    // That zombie consumes the next matching sample and dies on the failed
    // write. Everything after it is safe.
    //
    // The alternative is a timed `get` re-issued on a loop, which would make an
    // idle job cost a wake-up per period — trading the design's zero-idle-traffic
    // property for one sample. Not worth it; documented instead.
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;

    client
        .run(primitive(Primitive::Get, added("job7"), CONTROL, Some(ARRIVAL)))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    for _ in 0..2 {
        client.run(primitive(Primitive::Tell, hr("bed7", "70"), SOURCE, None)).await.unwrap();
    }

    let survived = client
        .run(primitive(
            Primitive::Ask,
            Term::new("hr", vec![Leaf::var("p"), Leaf::var("v")]),
            SOURCE,
            Some(ABSENCE),
        ))
        .await;

    assert!(
        survived.is_ok(),
        "at most one sample may be taken by the abandoned get, got {survived:?}"
    );
}

#[tokio::test]
async fn aggregator_should_reject_a_duplicate_identifier() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;

    // The same identifier again, while the first is still live.
    client
        .run(primitive(Primitive::Tell, directive("job7", "sum", "total(?p,?v)"), CONTROL, None))
        .await
        .unwrap();

    let refusal = client
        .run(primitive(
            Primitive::Ask,
            Term::new("rejected", vec![Leaf::atom("job7"), Leaf::var("why")]),
            CONTROL,
            Some(ARRIVAL),
        ))
        .await
        .unwrap();

    assert!(
        refusal.get("why").unwrap().contains("already running"),
        "got {refusal}"
    );
}

#[tokio::test]
async fn aggregator_should_reject_a_directive_beyond_its_capacity() {
    let service = start_service().await;
    start_aggregator(service, "1");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;

    client
        .run(primitive(Primitive::Tell, directive("job8", "mean", "mean(?p,?v)"), CONTROL, None))
        .await
        .unwrap();

    let refusal = client
        .run(primitive(
            Primitive::Ask,
            Term::new("rejected", vec![Leaf::atom("job8"), Leaf::var("why")]),
            CONTROL,
            Some(ARRIVAL),
        ))
        .await
        .unwrap();

    assert!(refusal.get("why").unwrap().contains("capacity"), "got {refusal}");
}

#[tokio::test]
async fn aggregator_should_run_two_jobs_independently() {
    let service = start_service().await;
    start_aggregator(service, "8");
    let client = Client::with_addr(service);
    install(&client, "job7", "mean", "mean(?p,?v)").await;
    install(&client, "job8", "count", "seen(?p,?v)").await;

    // One sample: whichever job consumes it, the other must not be blocked by
    // waiting for its own — each job has its own parked `get`.
    for _ in 0..6 {
        client.run(primitive(Primitive::Tell, hr("bed7", "70"), SOURCE, None)).await.unwrap();
    }

    let means = client
        .run(primitive(Primitive::Ask, mean_template(), SINK, Some(ARRIVAL)))
        .await;
    let counts = client
        .run(primitive(
            Primitive::Ask,
            Term::new("seen", vec![Leaf::var("p"), Leaf::var("v")]),
            SINK,
            Some(ARRIVAL),
        ))
        .await;

    assert!(means.is_ok(), "the mean job must produce");
    assert!(counts.is_ok(), "the count job must produce too");
}
