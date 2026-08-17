//! # Forwarder
//!
//! One forwarder per signature, each an independent loop of four coordination
//! steps. The loop is the whole of the bridge's logic:
//!
//! 1. `ask(f(?a₀,…))@outbox` on the **local** service. This suspends server-side
//!    until a matching term exists, so a forwarder with nothing to do costs one
//!    idle socket and no traffic.
//! 2. Rebuild the ground term from the bindings.
//! 3. `tell(f(v₀,…))@target` on the **parent** service, with the configured
//!    lifetime if any.
//! 4. `get(f(v₀,…))@outbox` on the local service, consuming what was forwarded.
//!
//! Reading before consuming is deliberate: a crash between steps 3 and 4 leaves
//! the term on the outbox and re-forwards it on restart. Delivery is therefore
//! **at-least-once**, never at-most-once.
//!
//! Transient link failures are retried with [`Backoff`], during which the term
//! simply stays on the outbox. Non-transient failures — a coordination failure
//! from the parent, a protocol disagreement — abandon the iteration rather than
//! retry it, so one poisonous term cannot stall a signature forever.

use std::sync::Arc;

use cbach_core::model::{
    action::{Action, Primitive},
    agent::Agent,
    term::{Leaf, Term},
    time::TimeSpec,
};

use cbach_client_kit::{backoff::Backoff, link::Link, retry::attempt};

use crate::config::BridgeConfig;
use crate::model::signature::Signature;

/// How long the local consuming `get` waits before giving up.
///
/// The term was present a moment earlier, so this bounds a race (an expiring
/// lifetime, another consumer) rather than a normal wait.
const CONSUME_TIMEOUT: TimeSpec = TimeSpec::Duration(5_000);

/// The outcome of one forwarding iteration.
#[derive(Debug, PartialEq, Eq)]
pub enum Forwarded {
    /// The term reached the parent and was consumed locally.
    Term(Term),
    /// The iteration was abandoned; whatever is left stays on the outbox.
    Abandoned(String),
}

impl Forwarded {
    /// `true` if a term completed the round trip.
    pub fn is_term(&self) -> bool {
        matches!(self, Forwarded::Term(_))
    }
}

/// The forwarding loop for one signature.
pub struct Forwarder<L>
where
    L: Link,
{
    signature: Signature,
    local: Arc<L>,
    parent: Arc<L>,
    outbox: Option<Leaf>,
    target: Option<Leaf>,
    lifetime: Option<TimeSpec>,
    backoff: Backoff,
}

impl<L> Forwarder<L>
where
    L: Link,
{
    /// Build the forwarder for `signature` over the two links.
    ///
    /// # Arguments
    ///
    /// - `signature`: the `(functor, arity)` family this forwarder carries.
    /// - `local`: the link to the service whose outbox is drained.
    /// - `parent`: the link to the service terms are pushed to.
    /// - `config`: the blackboards and lifetime to apply.
    pub fn new(
        signature: Signature,
        local: Arc<L>,
        parent: Arc<L>,
        config: &BridgeConfig,
    ) -> Self {
        Self {
            signature,
            local,
            parent,
            outbox: config.outbox.clone(),
            target: config.target.clone(),
            lifetime: config.lifetime.clone(),
            backoff: Backoff::default(),
        }
    }

    /// Replace the retry schedule (used by tests to retry without waiting).
    pub fn with_backoff(mut self, backoff: Backoff) -> Self {
        self.backoff = backoff;
        self
    }

    /// The signature this forwarder carries.
    pub fn signature(&self) -> &Signature {
        &self.signature
    }

    /// Forward terms until the task is dropped.
    ///
    /// Never returns: an idle forwarder is parked on step 1, and every failure
    /// mode either retries or abandons the current iteration.
    ///
    /// An abandoned iteration is followed by a backoff pause. Without it, a
    /// condition that abandons immediately — a service that keeps rejecting the
    /// term, a protocol disagreement — would spin the loop at full speed, which
    /// is precisely the CPU cost an edge gateway cannot afford.
    pub async fn run(mut self) {
        loop {
            match self.forward_once().await {
                Forwarded::Term(term) => {
                    println!("forwarded {term}");
                }
                Forwarded::Abandoned(reason) => {
                    let pause = self.backoff.next_delay();
                    eprintln!("{}: abandoned — {reason}; pausing {pause:?}", self.signature);
                    tokio::time::sleep(pause).await;
                }
            }
        }
    }

    /// Carry at most one term from the outbox to the parent.
    ///
    /// # Returns
    ///
    /// [`Forwarded::Term`] with the term that completed the round trip, or
    /// [`Forwarded::Abandoned`] with the reason the iteration stopped early.
    pub async fn forward_once(&mut self) -> Forwarded {
        let ask = self.located(Primitive::Ask, self.signature.template(), &self.outbox, None);
        let resolving = match attempt(&*self.local, ask, &mut self.backoff).await {
            Ok(resolving) => resolving,
            Err(error) => return Forwarded::Abandoned(format!("reading the outbox: {error}")),
        };

        let Some(term) = self.signature.ground(&resolving) else {
            return Forwarded::Abandoned(format!(
                "the outbox answered {} without binding every field of {}",
                resolving, self.signature
            ));
        };

        let push = self.located(
            Primitive::Tell,
            term.clone(),
            &self.target,
            self.lifetime.clone(),
        );
        if let Err(error) = attempt(&*self.parent, push, &mut self.backoff).await {
            return Forwarded::Abandoned(format!("pushing {term} to the parent: {error}"));
        }

        let consume = self.located(
            Primitive::Get,
            term.clone(),
            &self.outbox,
            Some(CONSUME_TIMEOUT),
        );
        if let Err(error) = attempt(&*self.local, consume, &mut self.backoff).await {
            // The parent already has it, so this is a duplicate risk, not a loss.
            return Forwarded::Abandoned(format!(
                "{term} reached the parent but could not be consumed locally \
                 (it may be forwarded again): {error}"
            ));
        }

        Forwarded::Term(term)
    }

    // One primitive on one blackboard, as a single-action agent.
    fn located(
        &self,
        primitive: Primitive,
        media: Term,
        location: &Option<Leaf>,
        timing: Option<TimeSpec>,
    ) -> Agent {
        Agent::Primitive(Action {
            primitive,
            media,
            location: location.clone(),
            timing,
            multiplicity: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    use cbach_core::model::{
        agent_resolving::AgentResolving, coordination_error::CoordinationError,
        matching::Bindings,
    };
    use cbach_rs::ClientError;

    use cbach_client_kit::link::MockLink;

    use crate::config::RawConfig;

    // A configuration naming both blackboards, so located primitives are exercised.
    fn config() -> BridgeConfig {
        BridgeConfig::parse(RawConfig {
            parent: Some("127.0.0.1:3000".to_string()),
            forward: Some("mean/2".to_string()),
            outbox: Some("outbox".to_string()),
            target: Some("ward".to_string()),
            ..RawConfig::default()
        })
        .unwrap()
    }

    // A configuration leaving both blackboards implicit.
    fn bare_config() -> BridgeConfig {
        BridgeConfig::parse(RawConfig {
            parent: Some("127.0.0.1:3000".to_string()),
            forward: Some("alarm/0".to_string()),
            ..RawConfig::default()
        })
        .unwrap()
    }

    fn resolving(pairs: &[(&str, &str)]) -> AgentResolving {
        let mut bindings = Bindings::new();
        for (var, value) in pairs {
            bindings.insert((*var).into(), (*value).into());
        }
        AgentResolving::new(bindings)
    }

    // A link recording every agent it was asked to run, answering from a script.
    fn scripted(replies: Vec<Result<AgentResolving, ClientError>>) -> (MockLink, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        let queue = Mutex::new(replies.into_iter());

        let mut link = MockLink::new();
        link.expect_run().returning(move |agent| {
            recorded.lock().unwrap().push(agent.to_string());
            let reply = queue
                .lock()
                .unwrap()
                .next()
                .unwrap_or_else(|| Err(ClientError::Transport("script exhausted".into())));
            Box::pin(async move { reply })
        });
        (link, seen)
    }

    // A forwarder whose retries cost no wall-clock time.
    fn forwarder(
        signature: Signature,
        local: MockLink,
        parent: MockLink,
        config: &BridgeConfig,
    ) -> Forwarder<MockLink> {
        Forwarder::new(signature, Arc::new(local), Arc::new(parent), config)
            .with_backoff(Backoff::new(Duration::ZERO, Duration::ZERO))
    }

    // As `forwarder`, but with the shortest schedule that still yields to the
    // runtime — used by the tests that drive the unbounded `run` loop, which a
    // truly zero pause would let spin without ever handing control back.
    fn looping_forwarder(
        signature: Signature,
        local: MockLink,
        parent: MockLink,
        config: &BridgeConfig,
    ) -> Forwarder<MockLink> {
        Forwarder::new(signature, Arc::new(local), Arc::new(parent), config)
            .with_backoff(Backoff::new(Duration::from_millis(2), Duration::from_millis(2)))
    }

    #[tokio::test]
    async fn forward_once_should_carry_a_term_to_the_parent() {
        let (local, local_seen) = scripted(vec![
            Ok(resolving(&[("a0", "bed7"), ("a1", "72")])), // the ask
            Ok(AgentResolving::empty()),                    // the get
        ]);
        let (parent, parent_seen) = scripted(vec![Ok(AgentResolving::empty())]);
        let mut forwarder = forwarder(Signature::new("mean", 2), local, parent, &config());

        let outcome = forwarder.forward_once().await;

        assert_eq!(outcome, Forwarded::Term(Term::new("mean", vec![
            Leaf::atom("bed7"),
            Leaf::atom("72"),
        ])));
        assert_eq!(
            *local_seen.lock().unwrap(),
            vec!["ask(mean(?a0,?a1))@outbox", "get{5000ms}(mean(bed7,72))@outbox"]
        );
        assert_eq!(*parent_seen.lock().unwrap(), vec!["tell(mean(bed7,72))@ward"]);
    }

    #[tokio::test]
    async fn forward_once_should_push_before_consuming() {
        // The order is what makes delivery at-least-once: were the get to come
        // first, a crash before the push would lose the term outright.
        let order = Arc::new(Mutex::new(Vec::new()));

        let local_order = Arc::clone(&order);
        let mut local = MockLink::new();
        let replies = Mutex::new(
            vec![Ok(resolving(&[("a0", "bed7"), ("a1", "72")])), Ok(AgentResolving::empty())]
                .into_iter(),
        );
        local.expect_run().returning(move |agent| {
            local_order.lock().unwrap().push(format!("local:{}", agent.to_string()));
            let reply = replies.lock().unwrap().next().unwrap();
            Box::pin(async move { reply })
        });

        let parent_order = Arc::clone(&order);
        let mut parent = MockLink::new();
        parent.expect_run().returning(move |_| {
            parent_order.lock().unwrap().push("parent:tell".to_string());
            Box::pin(async move { Ok(AgentResolving::empty()) })
        });

        let mut forwarder = forwarder(Signature::new("mean", 2), local, parent, &config());
        assert!(forwarder.forward_once().await.is_term());

        let order = order.lock().unwrap();
        assert!(order[0].starts_with("local:ask"), "first the non-destructive read");
        assert_eq!(order[1], "parent:tell", "then the push");
        assert!(order[2].starts_with("local:get"), "only then the local consume");
    }

    #[tokio::test]
    async fn forward_once_should_use_the_default_blackboards_when_unconfigured() {
        let (local, local_seen) =
            scripted(vec![Ok(AgentResolving::empty()), Ok(AgentResolving::empty())]);
        let (parent, parent_seen) = scripted(vec![Ok(AgentResolving::empty())]);
        let mut forwarder =
            forwarder(Signature::new("alarm", 0), local, parent, &bare_config());

        assert!(forwarder.forward_once().await.is_term());

        assert_eq!(*local_seen.lock().unwrap(), vec!["ask(alarm)", "get{5000ms}(alarm)"]);
        assert_eq!(*parent_seen.lock().unwrap(), vec!["tell(alarm)"]);
    }

    #[tokio::test]
    async fn forward_once_should_attach_the_configured_lifetime_to_the_push() {
        let mut config = bare_config();
        config.lifetime = Some(TimeSpec::millis(600_000));

        let (local, _) = scripted(vec![Ok(AgentResolving::empty()), Ok(AgentResolving::empty())]);
        let (parent, parent_seen) = scripted(vec![Ok(AgentResolving::empty())]);
        let mut forwarder = forwarder(Signature::new("alarm", 0), local, parent, &config);

        assert!(forwarder.forward_once().await.is_term());

        assert_eq!(*parent_seen.lock().unwrap(), vec!["tell{600000ms}(alarm)"]);
    }

    #[tokio::test]
    async fn forward_once_should_retry_a_transient_failure_on_the_local_link() {
        let (local, local_seen) = scripted(vec![
            Err(ClientError::Connect("refused".into())),
            Err(ClientError::Transport("reset".into())),
            Ok(AgentResolving::empty()), // the ask, third time lucky
            Ok(AgentResolving::empty()), // the get
        ]);
        let (parent, _) = scripted(vec![Ok(AgentResolving::empty())]);
        let mut forwarder =
            forwarder(Signature::new("alarm", 0), local, parent, &bare_config());

        assert!(forwarder.forward_once().await.is_term());

        assert_eq!(local_seen.lock().unwrap().len(), 4, "two retries, then ask and get");
    }

    #[tokio::test]
    async fn forward_once_should_retry_until_the_parent_comes_back() {
        let (local, _) = scripted(vec![Ok(AgentResolving::empty()), Ok(AgentResolving::empty())]);
        let (parent, parent_seen) = scripted(vec![
            Err(ClientError::Connect("refused".into())),
            Err(ClientError::Connect("refused".into())),
            Ok(AgentResolving::empty()),
        ]);
        let mut forwarder =
            forwarder(Signature::new("alarm", 0), local, parent, &bare_config());

        assert!(forwarder.forward_once().await.is_term());

        assert_eq!(parent_seen.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn forward_once_should_not_retry_a_coordination_failure_from_the_parent() {
        let (local, _) = scripted(vec![Ok(AgentResolving::empty())]);
        let (parent, parent_seen) = scripted(vec![Err(ClientError::Coordination(
            CoordinationError::OpenTerm("alarm".into()),
        ))]);
        let mut forwarder =
            forwarder(Signature::new("alarm", 0), local, parent, &bare_config());

        let outcome = forwarder.forward_once().await;

        assert!(matches!(outcome, Forwarded::Abandoned(reason) if reason.contains("parent")));
        assert_eq!(parent_seen.lock().unwrap().len(), 1, "a rejected term is not retried");
    }

    #[tokio::test]
    async fn forward_once_should_abandon_when_the_outbox_read_fails_semantically() {
        let (local, _) = scripted(vec![Err(ClientError::Protocol("bad tag".into()))]);
        let parent = MockLink::new(); // must never be reached
        let mut forwarder =
            forwarder(Signature::new("alarm", 0), local, parent, &bare_config());

        let outcome = forwarder.forward_once().await;

        assert!(matches!(outcome, Forwarded::Abandoned(reason) if reason.contains("outbox")));
    }

    #[tokio::test]
    async fn forward_once_should_abandon_when_a_field_is_left_unbound() {
        // The ask answered without binding a1, so no ground term can be rebuilt.
        let (local, _) = scripted(vec![Ok(resolving(&[("a0", "bed7")]))]);
        let parent = MockLink::new(); // must never be reached
        let mut forwarder = forwarder(Signature::new("mean", 2), local, parent, &config());

        let outcome = forwarder.forward_once().await;

        assert!(matches!(outcome, Forwarded::Abandoned(reason) if reason.contains("mean/2")));
    }

    #[tokio::test]
    async fn forward_once_should_report_a_duplicate_risk_when_the_local_consume_fails() {
        let (local, _) = scripted(vec![
            Ok(AgentResolving::empty()),
            Err(ClientError::Coordination(CoordinationError::Timeout("get(alarm)".into()))),
        ]);
        let (parent, _) = scripted(vec![Ok(AgentResolving::empty())]);
        let mut forwarder =
            forwarder(Signature::new("alarm", 0), local, parent, &bare_config());

        let outcome = forwarder.forward_once().await;

        assert!(
            matches!(outcome, Forwarded::Abandoned(reason) if reason.contains("forwarded again")),
            "a term the parent already holds must be reported as a duplicate risk"
        );
    }

    // Drive an unbounded `run` until `reached` holds, then cancel it.
    async fn drive_until(
        forwarder: Forwarder<MockLink>,
        reached: impl Fn() -> bool,
    ) {
        let task = tokio::spawn(forwarder.run());
        for _ in 0..500 {
            if reached() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        task.abort();
    }

    #[tokio::test]
    async fn run_should_keep_forwarding_until_dropped() {
        let (local, local_seen) = scripted(vec![
            Ok(AgentResolving::empty()),
            Ok(AgentResolving::empty()),
            Ok(AgentResolving::empty()),
            Ok(AgentResolving::empty()),
        ]);
        let (parent, _) = scripted(vec![
            Ok(AgentResolving::empty()),
            Ok(AgentResolving::empty()),
            Ok(AgentResolving::empty()),
        ]);
        let forwarder =
            looping_forwarder(Signature::new("alarm", 0), local, parent, &bare_config());
        let seen = Arc::clone(&local_seen);

        drive_until(forwarder, || seen.lock().unwrap().len() >= 3).await;

        assert!(
            seen.lock().unwrap().len() >= 3,
            "the loop must start a second iteration after the first completes"
        );
    }

    #[tokio::test]
    async fn run_should_pause_and_continue_after_an_abandoned_iteration() {
        // Every read fails semantically, so every iteration abandons. The loop
        // must survive that — and pace itself rather than spin.
        let calls = Arc::new(Mutex::new(0usize));
        let counter = Arc::clone(&calls);
        let mut local = MockLink::new();
        local.expect_run().returning(move |_| {
            *counter.lock().unwrap() += 1;
            Box::pin(async { Err(ClientError::Protocol("bad tag".into())) })
        });

        let forwarder = looping_forwarder(
            Signature::new("alarm", 0),
            local,
            MockLink::new(),
            &bare_config(),
        );
        let seen = Arc::clone(&calls);

        drive_until(forwarder, || *seen.lock().unwrap() >= 2).await;

        assert!(
            *calls.lock().unwrap() >= 2,
            "an abandoned iteration must not stop the loop"
        );
    }

    #[test]
    fn signature_should_report_what_the_forwarder_carries() {
        let (local, _) = scripted(vec![]);
        let (parent, _) = scripted(vec![]);
        let forwarder = forwarder(Signature::new("mean", 2), local, parent, &config());

        assert_eq!(forwarder.signature(), &Signature::new("mean", 2));
    }

    #[test]
    fn forwarded_should_report_whether_a_term_completed() {
        assert!(Forwarded::Term(Term::atom("alarm")).is_term());
        assert!(!Forwarded::Abandoned("nope".into()).is_term());
    }
}
