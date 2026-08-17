//! Summarise and flush, over a two-layer deployment, end to end.
//!
//! ```text
//!  sensor clients     edge gateway                          upper layer
//!  ──────────         ─────────────────────────             ────────────
//!  tell(hr(…))  ───▶  hr_in ──[aggregator]──▶ outbox ──[bridge]──▶ ward
//! ```
//!
//! Four processes' worth of behaviour in one test binary: sensor clients, a
//! gateway service, an aggregator, a bridge, and an upper-layer service. It is
//! the only test in the workspace that exercises **summarise** and **flush**
//! together, and so the platform's own evidence for the claim both
//! `docs/distribution.md` and `docs/aggregation.md` make — that the raw stream
//! never leaves the lower layer.
//!
//! The heart-rate vocabulary is illustrative and comes from the demonstration
//! application (see `docs/architecture.md`), which is where the scenario itself
//! is deployed and asserted. Nothing here depends on that application.
//!
//! Note what is *not* here: no rule engine, and no addition to the service, the
//! protocol or the model. The whole pipeline is three ordinary clients of two
//! unmodified services.

use std::net::SocketAddr;

use cbach_aggregator::aggregator::Aggregator;
use cbach_aggregator::config::{AggregatorConfig, RawConfig as AggRawConfig};
use cbach_bridge::bridge::Bridge;
use cbach_bridge::config::{BridgeConfig, RawConfig as BridgeRawConfig};
use cbach_client_kit::testing::start_service;
use cbach_core::model::{
    action::{Action, Primitive},
    agent::Agent,
    coordination_error::CoordinationError,
    term::{Leaf, Term},
    time::TimeSpec,
};
use cbach_rs::{Client, ClientError};

/// Where directives arrive on the gateway.
const CONTROL: &str = "control";
/// Where the beds' raw readings land.
const SOURCE: &str = "hr_in";
/// The gateway's staging blackboard, drained by the bridge.
const OUTBOX: &str = "outbox";
/// The ward's blackboard, where summaries arrive.
const WARD: &str = "ward";
/// The aggregation window, in seconds.
const WINDOW: &str = "1";
/// How long a test waits for something to happen.
const ARRIVAL: u64 = 6_000;
/// How long a test waits before concluding something is *not* happening.
const ABSENCE: u64 = 2_500;

fn primitive(primitive: Primitive, media: Term, blackboard: &str, timeout_ms: Option<u64>) -> Agent {
    Agent::Primitive(Action {
        primitive,
        media,
        location: Some(Leaf::atom(blackboard)),
        timing: timeout_ms.map(TimeSpec::millis),
        multiplicity: 1,
    })
}

// The gateway's aggregator: hr(?p,?v) on hr_in → mean(?p,?v) on outbox.
fn start_aggregator(gateway: SocketAddr) {
    let config = AggregatorConfig::parse(AggRawConfig {
        service: Some(gateway.to_string()),
        control: Some(CONTROL.to_string()),
        jobs: Some("8".to_string()),
    })
    .unwrap();
    tokio::spawn(Aggregator::new(config).run());
}

// The gateway's bridge: mean/2 from outbox up to the ward.
fn start_bridge(gateway: SocketAddr, ward: SocketAddr) {
    let config = BridgeConfig::parse(BridgeRawConfig {
        local: Some(gateway.to_string()),
        parent: Some(ward.to_string()),
        forward: Some("mean/2".to_string()),
        outbox: Some(OUTBOX.to_string()),
        target: Some(WARD.to_string()),
        ..BridgeRawConfig::default()
    })
    .unwrap();
    tokio::spawn(Bridge::new(config).run());
}

// Install the summarise job and wait for its acknowledgement.
async fn install_summariser(client: &Client) {
    let directive = Term::new(
        "new",
        vec![
            Leaf::atom("floor3"),
            Leaf::atom(SOURCE),
            Leaf::atom("hr(?p,?v)"),
            Leaf::atom(OUTBOX),
            Leaf::atom("mean(?p,?v)"),
            Leaf::atom("mean"),
            Leaf::atom("v"),
            Leaf::atom(WINDOW),
        ],
    );

    client.run(primitive(Primitive::Tell, directive, CONTROL, None)).await.unwrap();
    client
        .run(primitive(
            Primitive::Ask,
            Term::new("added", vec![Leaf::atom("floor3")]),
            CONTROL,
            Some(ARRIVAL),
        ))
        .await
        .expect("the summarise job is acknowledged");
}

// A bed reporting `count` readings.
async fn report(client: &Client, patient: &str, values: &[&str]) {
    for value in values {
        client
            .run(primitive(
                Primitive::Tell,
                Term::new("hr", vec![Leaf::atom(patient), Leaf::atom(*value)]),
                SOURCE,
                None,
            ))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_summarised_link_should_deliver_means_upward_without_the_raw_stream() {
    let gateway = start_service().await;
    let ward = start_service().await;
    start_aggregator(gateway);
    start_bridge(gateway, ward);

    let floor = Client::with_addr(gateway);
    install_summariser(&floor).await;

    // Two beds, several readings each — the traffic a floor actually produces.
    report(&floor, "bed7", &["70", "72", "74", "72"]).await;
    report(&floor, "bed3", &["80", "82"]).await;

    // The ward receives one summary per patient…
    let upstairs = Client::with_addr(ward);
    let bed7 = upstairs
        .run(primitive(
            Primitive::Ask,
            Term::new("mean", vec![Leaf::atom("bed7"), Leaf::var("v")]),
            WARD,
            Some(ARRIVAL),
        ))
        .await
        .expect("bed7's summary must reach the ward");
    assert_eq!(bed7.get("v"), Some("72"), "the mean of 70, 72, 74, 72");

    let bed3 = upstairs
        .run(primitive(
            Primitive::Ask,
            Term::new("mean", vec![Leaf::atom("bed3"), Leaf::var("v")]),
            WARD,
            Some(ARRIVAL),
        ))
        .await
        .expect("bed3's summary must reach the ward");
    assert_eq!(bed3.get("v"), Some("81"));

    // …and never a raw reading. Six samples became two summaries: this is the
    // data-reduction claim, measured.
    let raw = upstairs
        .run(primitive(
            Primitive::Ask,
            Term::new("hr", vec![Leaf::var("p"), Leaf::var("v")]),
            WARD,
            Some(ABSENCE),
        ))
        .await;

    assert!(
        matches!(raw, Err(ClientError::Coordination(CoordinationError::Timeout(_)))),
        "the raw stream must never leave the floor, got {raw:?}"
    );
}

#[tokio::test]
async fn a_flushed_gateway_should_retain_neither_raw_samples_nor_summaries() {
    let gateway = start_service().await;
    let ward = start_service().await;
    start_aggregator(gateway);
    start_bridge(gateway, ward);

    let floor = Client::with_addr(gateway);
    install_summariser(&floor).await;
    report(&floor, "bed7", &["70", "72"]).await;

    // Wait for the trip to complete before judging what is left behind.
    Client::with_addr(ward)
        .run(primitive(
            Primitive::Ask,
            Term::new("mean", vec![Leaf::var("p"), Leaf::var("v")]),
            WARD,
            Some(ARRIVAL),
        ))
        .await
        .unwrap();

    // The aggregator flushed the samples; the bridge flushed the summary. The
    // gateway's memory does not grow with the stream — the footprint claim.
    let samples_gone = floor
        .run(primitive(
            Primitive::Nask,
            Term::new("hr", vec![Leaf::var("p"), Leaf::var("v")]),
            SOURCE,
            Some(ARRIVAL),
        ))
        .await;
    let outbox_gone = floor
        .run(primitive(
            Primitive::Nask,
            Term::new("mean", vec![Leaf::var("p"), Leaf::var("v")]),
            OUTBOX,
            Some(ARRIVAL),
        ))
        .await;

    assert!(samples_gone.is_ok(), "the raw samples must be flushed");
    assert!(outbox_gone.is_ok(), "the outbox must be flushed once forwarded");
}
