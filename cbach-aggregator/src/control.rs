//! # Control
//!
//! The loop that turns directives into jobs.
//!
//! ```text
//! get(new(?id,…))@control   →  validate  →  tell(added(ID))@control      → spawn
//!                                        ↘  tell(rejected(ID,"…"))@control
//! ```
//!
//! A configuration channel that cannot say **no** is not a configuration
//! channel: without `rejected`, a malformed directive would be indistinguishable
//! from a slow one and the requester's `ask(added(ID))` would park for ever. The
//! requester's idiom is therefore one agent —
//! `ask(added(job7)) + ask(rejected(job7,?why))` — a choice whose losing branch
//! is an `ask`, which the engine discards cleanly on the next matching `tell`.
//!
//! ## The registration race that is not a race
//!
//! `tell(added(ID))` happens *before* the spawned job arms its
//! `nask(added(ID))`, so a requester could cancel in between. That is harmless,
//! and it is the absence test's shape that makes it so: a `nask` on a term that
//! is *already absent* succeeds immediately, so the job cancels itself before its
//! first sample rather than running on unnoticed.

use std::sync::Arc;

use cbach_core::model::{
    action::{Action, Primitive},
    agent::Agent,
    term::{Leaf, Term},
};
use cbach_client_kit::{backoff::Backoff, link::Link, retry::attempt};

use crate::model::directive::{Directive, rejected};

/// Starts a validated directive.
///
/// A trait so the control loop can be tested without spawning anything.
pub trait JobStarter: Send + Sync {
    /// Start `directive`.
    ///
    /// Synchronous by design: control must be back on its `get` before the
    /// requester's next directive lands.
    ///
    /// # Errors
    ///
    /// The reason the job could not start — a duplicate identifier, or capacity.
    fn start(&self, directive: Directive) -> Result<(), String>;
}

/// The outcome of handling one directive.
#[derive(Debug, PartialEq, Eq)]
pub enum Accepted {
    /// A job was started and acknowledged.
    Registered(Box<str>),
    /// The directive was refused, and the requester told why.
    Rejected(Box<str>, String),
    /// The iteration was abandoned before a directive could be handled.
    Abandoned(String),
}

/// The directive-accepting loop.
pub struct Control<L, S>
where
    L: Link,
    S: JobStarter,
{
    link: Arc<L>,
    control: Leaf,
    starter: Arc<S>,
    backoff: Backoff,
}

impl<L, S> Control<L, S>
where
    L: Link,
    S: JobStarter,
{
    /// Build the loop over its control link.
    ///
    /// # Arguments
    ///
    /// - `link`: parks on `get(new(…))@control`.
    /// - `control`: the blackboard directives arrive on.
    /// - `starter`: what turns an accepted directive into a running job.
    pub fn new(link: Arc<L>, control: Leaf, starter: Arc<S>) -> Self {
        Self { link, control, starter, backoff: Backoff::default() }
    }

    /// Replace the retry schedule (used by tests to retry without waiting).
    pub fn with_backoff(mut self, backoff: Backoff) -> Self {
        self.backoff = backoff;
        self
    }

    /// Accept, validate and register at most one directive.
    ///
    /// # Returns
    ///
    /// What became of it. Never fails outright: a directive's problems are the
    /// requester's to hear about, not the process's to die of.
    pub async fn accept_once(&mut self) -> Accepted {
        let waiting = self.located(Primitive::Get, Directive::template(), &self.control);
        let resolving = match attempt(&*self.link, waiting, &mut self.backoff).await {
            Ok(resolving) => resolving,
            Err(error) => return Accepted::Abandoned(format!("reading a directive: {error}")),
        };

        let directive = match Directive::from_bindings(&resolving) {
            Ok(directive) => directive,
            Err(rejection) => {
                let Some(id) = rejection.id else {
                    // Nothing to address the refusal to.
                    return Accepted::Abandoned(format!(
                        "a directive without a readable identifier: {}",
                        rejection.reason
                    ));
                };
                return self.refuse(&id, rejection.reason).await;
            }
        };

        let id = directive.id.clone();
        if let Err(reason) = self.starter.start(directive) {
            return self.refuse(&id, reason).await;
        }

        // The acknowledgement, which is also the requester's cancel handle.
        let ack = self.located(Primitive::Tell, crate::model::directive::added(&id), &self.control);
        if let Err(error) = attempt(&*self.link, ack, &mut self.backoff).await {
            return Accepted::Abandoned(format!("acknowledging {id}: {error}"));
        }
        Accepted::Registered(id)
    }

    /// Accept directives until the task is dropped.
    ///
    /// An abandoned iteration pauses on the backoff: a condition that abandons
    /// immediately would otherwise spin the loop at full speed.
    pub async fn run(mut self) {
        loop {
            match self.accept_once().await {
                Accepted::Registered(id) => println!("registered {id}"),
                Accepted::Rejected(id, reason) => eprintln!("rejected {id}: {reason}"),
                Accepted::Abandoned(reason) => {
                    let pause = self.backoff.next_delay();
                    eprintln!("control: abandoned — {reason}; pausing {pause:?}");
                    tokio::time::sleep(pause).await;
                }
            }
        }
    }

    // Tell the requester why, and report what happened.
    async fn refuse(&mut self, id: &str, reason: String) -> Accepted {
        let refusal = self.located(Primitive::Tell, rejected(id, &reason), &self.control);
        if let Err(error) = attempt(&*self.link, refusal, &mut self.backoff).await {
            return Accepted::Abandoned(format!("refusing {id}: {error}"));
        }
        Accepted::Rejected(id.into(), reason)
    }

    // One primitive on the control blackboard.
    fn located(&self, primitive: Primitive, media: Term, location: &Leaf) -> Agent {
        Agent::Primitive(Action {
            primitive,
            media,
            location: Some(location.clone()),
            timing: None,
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
        agent_resolving::AgentResolving, coordination_error::CoordinationError, matching::Bindings,
    };
    use cbach_client_kit::link::MockLink;
    use cbach_rs::ClientError;

    // A starter that always accepts, recording what it was given.
    struct Accepting(Mutex<Vec<Box<str>>>);
    impl JobStarter for Accepting {
        fn start(&self, directive: Directive) -> Result<(), String> {
            self.0.lock().unwrap().push(directive.id);
            Ok(())
        }
    }

    // A starter that always refuses.
    struct Refusing(String);
    impl JobStarter for Refusing {
        fn start(&self, _directive: Directive) -> Result<(), String> {
            Err(self.0.clone())
        }
    }

    fn directive_bindings(overrides: &[(&str, &str)]) -> AgentResolving {
        let mut map = Bindings::new();
        for (var, value) in [
            ("id", "job7"),
            ("origin", "hr_in"),
            ("origin_pattern", "hr(?p,?v)"),
            ("target", "outbox"),
            ("target_pattern", "mean(?p,?v)"),
            ("operation", "mean"),
            ("agg", "v"),
            ("window", "600"),
        ] {
            map.insert(var.into(), value.into());
        }
        for (var, value) in overrides {
            map.insert((*var).into(), (*value).into());
        }
        AgentResolving::new(map)
    }

    // A link answering from a script and recording every agent it ran.
    fn scripted(
        replies: Vec<Result<AgentResolving, ClientError>>,
    ) -> (MockLink, Arc<Mutex<Vec<String>>>) {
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
                .unwrap_or_else(|| Ok(AgentResolving::empty()));
            Box::pin(async move { reply })
        });
        (link, seen)
    }

    fn control<S: JobStarter>(link: MockLink, starter: Arc<S>) -> Control<MockLink, S> {
        Control::new(Arc::new(link), Leaf::atom("control"), starter)
            .with_backoff(Backoff::new(Duration::ZERO, Duration::ZERO))
    }

    #[tokio::test]
    async fn accept_once_should_park_a_get_on_the_directive_template() {
        let (link, seen) = scripted(vec![Ok(directive_bindings(&[]))]);
        let mut control = control(link, Arc::new(Accepting(Mutex::new(Vec::new()))));

        control.accept_once().await;

        assert!(
            seen.lock().unwrap()[0].starts_with("get(new(?"),
            "got {:?}",
            seen.lock().unwrap()
        );
    }

    #[tokio::test]
    async fn accept_once_should_register_and_acknowledge_a_valid_directive() {
        let (link, seen) = scripted(vec![Ok(directive_bindings(&[]))]);
        let starter = Arc::new(Accepting(Mutex::new(Vec::new())));
        let mut control = control(link, Arc::clone(&starter));

        let outcome = control.accept_once().await;

        assert_eq!(outcome, Accepted::Registered("job7".into()));
        assert_eq!(&*starter.0.lock().unwrap()[0], "job7");
        assert_eq!(seen.lock().unwrap()[1], "tell(added(job7))@control");
    }

    #[tokio::test]
    async fn accept_once_should_reject_a_malformed_directive_with_a_reason() {
        let (link, seen) = scripted(vec![Ok(directive_bindings(&[("operation", "median")]))]);
        let mut control = control(link, Arc::new(Accepting(Mutex::new(Vec::new()))));

        let outcome = control.accept_once().await;

        assert!(matches!(outcome, Accepted::Rejected(id, _) if &*id == "job7"));
        assert!(
            seen.lock().unwrap()[1].starts_with("tell(rejected(job7,"),
            "got {:?}",
            seen.lock().unwrap()
        );
    }

    #[tokio::test]
    async fn accept_once_should_not_acknowledge_a_rejected_directive() {
        let (link, seen) = scripted(vec![Ok(directive_bindings(&[("window", "0")]))]);
        let mut control = control(link, Arc::new(Accepting(Mutex::new(Vec::new()))));

        control.accept_once().await;

        assert!(
            !seen.lock().unwrap().iter().any(|agent| agent.contains("added(")),
            "a refused directive must not be acknowledged"
        );
    }

    #[tokio::test]
    async fn accept_once_should_reject_a_directive_the_starter_refuses() {
        let (link, seen) = scripted(vec![Ok(directive_bindings(&[]))]);
        let starter = Arc::new(Refusing("job7 is already running".into()));
        let mut control = control(link, starter);

        let outcome = control.accept_once().await;

        assert!(matches!(outcome, Accepted::Rejected(_, reason) if reason.contains("already")));
        assert!(seen.lock().unwrap()[1].contains("rejected(job7"));
    }

    #[tokio::test]
    async fn accept_once_should_abandon_a_directive_without_an_identifier() {
        // Nothing to address a refusal to, so it can only be logged.
        let (link, _) = scripted(vec![Ok(AgentResolving::empty())]);
        let mut control = control(link, Arc::new(Accepting(Mutex::new(Vec::new()))));

        let outcome = control.accept_once().await;

        assert!(matches!(outcome, Accepted::Abandoned(reason) if reason.contains("identifier")));
    }

    #[tokio::test]
    async fn accept_once_should_abandon_a_semantic_link_failure() {
        let (link, _) = scripted(vec![Err(ClientError::Coordination(
            CoordinationError::UnboundLocation("control".into()),
        ))]);
        let mut control = control(link, Arc::new(Accepting(Mutex::new(Vec::new()))));

        let outcome = control.accept_once().await;

        assert!(matches!(outcome, Accepted::Abandoned(reason) if reason.contains("directive")));
    }

    #[tokio::test]
    async fn run_should_keep_accepting_after_a_rejection() {
        let (link, seen) = scripted(vec![
            Ok(directive_bindings(&[("operation", "median")])),
            Ok(AgentResolving::empty()), // the rejected tell
            Ok(directive_bindings(&[("id", "job8")])),
        ]);
        let starter = Arc::new(Accepting(Mutex::new(Vec::new())));
        let control = control(link, Arc::clone(&starter));

        let task = tokio::spawn(control.run());
        for _ in 0..200 {
            if !starter.0.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        task.abort();

        assert_eq!(
            &*starter.0.lock().unwrap()[0],
            "job8",
            "a rejection must not stop the loop; saw {:?}",
            seen.lock().unwrap()
        );
    }
}
