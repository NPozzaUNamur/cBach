//! # Job
//!
//! One running directive: consume, accumulate, emit on the tick, stop on
//! cancellation.
//!
//! ## Why three tasks and not one `select!`
//!
//! A job waits on three things at once — a sample, the window's end, and its own
//! cancellation — and two of those are *parked coordination primitives*. It is
//! tempting to `select!` over the primitives directly. That would be a bug.
//! Dropping a [`Link::run`] future abandons a
//! request the service has already accepted: the reply is still coming, nobody
//! reads it, and the next request on that connection reads it as its own. Worse,
//! a `get` abandoned that way may have consumed a term whose answer is then
//! thrown away — silent data loss, from a client whose whole job is not to lose
//! data.
//!
//! So each parked primitive gets its **own task and its own link**, and the job
//! selects only over channels and a timer, all of which are cancel-safe:
//!
//! ```text
//!   consumer task ──mpsc(Bindings)──▶  job  ──▶ emitter link
//!   canceller task ──oneshot(())───▶  job
//! ```
//!
//! The `mpsc` is **bounded**, and that is deliberate. While an emission is in
//! flight the job is not draining; the channel fills; the consumer blocks on
//! `send` and therefore does not issue its next `get`. Unconsumed samples stay on
//! the blackboard instead of being consumed into a buffer that then overflows.
//! Backpressure reaches the medium, which is where it belongs.
//!
//! ## Two clocks that are not the same clock
//!
//! The window is a *local* `tokio` interval, not a coordination event. Two
//! aggregators on two gateways are therefore unaligned, and a consumer combining
//! their outputs is combining unaligned windows. This is the no-shared-clock
//! problem step 6 avoided by never letting a deadline cross a link — here nothing
//! crosses, but the effects do, and it belongs in the limitations.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cbach_core::model::{
    action::{Action, Primitive},
    agent::Agent,
    matching::Bindings,
    term::{Leaf, Term},
    time::TimeSpec,
};
use cbach_client_kit::{
    backoff::Backoff,
    link::Link,
    retry::{attempt, attempt_until},
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::MissedTickBehavior;

use crate::model::directive::Directive;
use crate::window::Window;

/// How many consumed samples may wait ahead of the job before the consumer is
/// made to wait — and so stops draining the blackboard.
const SAMPLE_BUFFER: usize = 1_024;

/// How long the teardown `get` asks the *service* to wait.
const TEARDOWN_TIMEOUT: TimeSpec = TimeSpec::Duration(500);

/// How long this side waits for that answer before giving up on it.
///
/// The service honours the budget above, but a link that is *down* answers
/// nothing at all, and a job's exit must not wait on a dead socket.
const TEARDOWN_GRACE: Duration = Duration::from_secs(2);

/// Why a job stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// Its acknowledgement was consumed.
    Cancelled,
    /// It could not continue.
    Failed(String),
}

/// A running directive.
pub struct Job<L>
where
    L: Link + 'static,
{
    directive: Arc<Directive>,
    origin: Arc<L>,
    control: Arc<L>,
    emitter: Arc<L>,
    control_bb: Leaf,
    backoff: Backoff,
}

impl<L> Job<L>
where
    L: Link + 'static,
{
    /// Build a job over its three links.
    ///
    /// # Arguments
    ///
    /// - `directive`: the validated job.
    /// - `origin`: parks on `get(origin_pattern)@origin` — its own link, because
    ///   it is suspended most of the time.
    /// - `control`: parks on `nask(added(ID))@control` — likewise, and for the
    ///   whole life of the job.
    /// - `emitter`: used in brief bursts, so it may be shared between jobs.
    /// - `control_bb`: the blackboard the acknowledgement lives on.
    pub fn new(
        directive: Arc<Directive>,
        origin: Arc<L>,
        control: Arc<L>,
        emitter: Arc<L>,
        control_bb: Leaf,
    ) -> Self {
        Self { directive, origin, control, emitter, control_bb, backoff: Backoff::default() }
    }

    /// Replace the retry schedule (used by tests to retry without waiting).
    pub fn with_backoff(mut self, backoff: Backoff) -> Self {
        self.backoff = backoff;
        self
    }

    /// Run until cancelled.
    ///
    /// # Returns
    ///
    /// [`Ended::Cancelled`] when the acknowledgement was consumed, or
    /// [`Ended::Failed`] when the job could not continue.
    pub async fn run(mut self) -> Ended {
        let (samples_tx, mut samples) = mpsc::channel::<Bindings>(SAMPLE_BUFFER);
        let (cancel_tx, mut cancelled) = oneshot::channel::<()>();

        let consumer = tokio::spawn(Self::consume(
            Arc::clone(&self.origin),
            self.consume_agent(),
            samples_tx,
            self.backoff.clone(),
        ));
        let canceller = tokio::spawn(Self::watch(
            Arc::clone(&self.control),
            self.cancel_agent(),
            cancel_tx,
            self.backoff.clone(),
        ));

        let mut window = Window::new(Arc::clone(&self.directive));
        // `interval` would fire immediately and flush an empty first window;
        // `Skip` keeps later windows on the original phase rather than drifting
        // by however long an emission took.
        let mut ticker = tokio::time::interval_at(
            tokio::time::Instant::now() + self.directive.window,
            self.directive.window,
        );
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        let ended = loop {
            tokio::select! {
                // Cancellation is destructive, so it must win a tie against a
                // flush it would otherwise race.
                biased;

                _ = &mut cancelled => break Ended::Cancelled,

                _ = ticker.tick() => self.emit(&mut window).await,

                sample = samples.recv() => match sample {
                    Some(bindings) => { window.accept(&bindings); }
                    None => break Ended::Failed("the origin consumer stopped".into()),
                },
            }
        };

        consumer.abort();
        canceller.abort();
        self.teardown().await;
        ended
    }

    // Flush the window and place each aggregate, reporting what was unusable.
    async fn emit(&mut self, window: &mut Window) {
        let dropped = window.dropped();
        let terms = window.flush();
        if dropped > 0 {
            eprintln!("{}: {dropped} sample(s) unusable this window", self.directive.id);
        }

        // An aggregate that misses its successor's window is worthless, and
        // queueing it is how a constant-memory client acquires a queue.
        let deadline = Instant::now() + self.directive.window;
        for term in terms {
            let agent = self.tell_agent(term.clone());
            if let Err(error) =
                attempt_until(&*self.emitter, agent, &mut self.backoff, deadline).await
            {
                eprintln!("{}: dropped {term}: {error}", self.directive.id);
            }
        }
    }

    // Reclaim the acknowledgement on the way out.
    //
    // After a cancellation the term is already gone and this times out harmlessly.
    // Otherwise it removes a registration that now lies, and — the real point —
    // wakes this job's own parked nask, which is the only mitigation a client has
    // for the engine's habit of leaving an abandoned nask in its bucket.
    async fn teardown(&self) {
        let agent = Agent::Primitive(Action {
            primitive: Primitive::Get,
            media: self.directive.added(),
            location: Some(self.control_bb.clone()),
            timing: Some(TEARDOWN_TIMEOUT),
            multiplicity: 1,
        });
        // Abandoning this request mid-flight is normally forbidden — it would
        // leave the reply on the socket for the next caller. It is safe here and
        // only here: the control link belongs to this job alone and is dropped
        // with it, so there is no next caller.
        let _ = tokio::time::timeout(TEARDOWN_GRACE, self.control.run(agent)).await;
    }

    // `get(origin_pattern)@origin`.
    fn consume_agent(&self) -> Agent {
        Agent::Primitive(Action {
            primitive: Primitive::Get,
            media: self.directive.origin_pattern.clone(),
            location: Some(self.directive.origin.clone()),
            timing: None,
            multiplicity: 1,
        })
    }

    // `nask(added(ID))@control` — succeeds the moment the term is consumed.
    fn cancel_agent(&self) -> Agent {
        Agent::Primitive(Action {
            primitive: Primitive::Nask,
            media: self.directive.added(),
            location: Some(self.control_bb.clone()),
            timing: None,
            multiplicity: 1,
        })
    }

    // `tell(term)@target`.
    fn tell_agent(&self, term: Term) -> Agent {
        Agent::Primitive(Action {
            primitive: Primitive::Tell,
            media: term,
            location: Some(self.directive.target.clone()),
            timing: None,
            multiplicity: 1,
        })
    }

    // Park on the origin blackboard, forwarding each sample's bindings.
    //
    // Its own task, so the job may stop waiting for a sample without abandoning
    // an in-flight `get`.
    async fn consume(
        link: Arc<L>,
        agent: Agent,
        samples: mpsc::Sender<Bindings>,
        mut backoff: Backoff,
    ) {
        loop {
            match attempt(&*link, agent.clone(), &mut backoff).await {
                Ok(resolving) => {
                    // A full channel blocks here, which stops the next `get` and
                    // leaves the surplus on the blackboard. That is the intent.
                    if samples.send(resolving.bindings).await.is_err() {
                        return;
                    }
                }
                Err(error) => {
                    eprintln!("consuming {agent}: {error}");
                    return;
                }
            }
        }
    }

    // Park on `nask(added(ID))`; the send lands when the term is consumed.
    async fn watch(link: Arc<L>, agent: Agent, cancelled: oneshot::Sender<()>, mut backoff: Backoff) {
        match attempt(&*link, agent.clone(), &mut backoff).await {
            Ok(_) => {
                let _ = cancelled.send(());
            }
            Err(error) => eprintln!("watching {agent}: {error}"),
        }
    }
}

/// The bounded buffer between a job's consumer and its accumulator.
pub const fn sample_buffer() -> usize {
    SAMPLE_BUFFER
}

/// The tumbling window's first tick, for documentation and tests: a window never
/// flushes before it has elapsed once.
pub const fn first_tick_after(window: Duration) -> Duration {
    window
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use cbach_core::model::{agent_resolving::AgentResolving, coordination_error::CoordinationError};
    use cbach_client_kit::link::MockLink;
    use cbach_rs::ClientError;

    // A directive over `hr(?p,?v)` → `mean(?p,?v)` with a very short window.
    fn directive(overrides: &[(&str, &str)]) -> Arc<Directive> {
        let mut map = Bindings::new();
        for (var, value) in [
            ("id", "job7"),
            ("origin", "hr_in"),
            ("origin_pattern", "hr(?p,?v)"),
            ("target", "outbox"),
            ("target_pattern", "mean(?p,?v)"),
            ("operation", "mean"),
            ("agg", "v"),
            ("window", "1"),
        ] {
            map.insert(var.into(), value.into());
        }
        for (var, value) in overrides {
            map.insert((*var).into(), (*value).into());
        }
        Arc::new(Directive::from_bindings(&AgentResolving::new(map)).unwrap())
    }

    fn resolving(pairs: &[(&str, &str)]) -> AgentResolving {
        let mut bindings = Bindings::new();
        for (var, value) in pairs {
            bindings.insert((*var).into(), (*value).into());
        }
        AgentResolving::new(bindings)
    }

    // A link answering from a script, then parking for ever.
    fn scripted(replies: Vec<Result<AgentResolving, ClientError>>) -> MockLink {
        let queue = Mutex::new(replies.into_iter());
        let mut link = MockLink::new();
        link.expect_run().returning(move |_agent| {
            let reply = queue.lock().unwrap().next();
            Box::pin(async move {
                match reply {
                    Some(reply) => reply,
                    // Nothing more to say: park, as a suspended primitive would.
                    None => std::future::pending().await,
                }
            })
        });
        link
    }

    // A link recording every agent it ran, always succeeding.
    fn recording() -> (MockLink, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        let mut link = MockLink::new();
        link.expect_run().returning(move |agent| {
            recorded.lock().unwrap().push(agent.to_string());
            Box::pin(async { Ok(AgentResolving::empty()) })
        });
        (link, seen)
    }

    // A link that never answers — the shape of a parked primitive.
    fn parked() -> MockLink {
        scripted(vec![])
    }

    fn instant() -> Backoff {
        Backoff::new(Duration::ZERO, Duration::ZERO)
    }

    #[tokio::test]
    async fn run_should_park_a_get_on_the_origin_and_a_nask_on_the_registration() {
        let (origin, origin_seen) = recording();
        let (control, control_seen) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(origin),
            Arc::new(control),
            Arc::new(parked()),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        // `run` ends as soon as the recording control link answers the nask.
        let ended = tokio::time::timeout(Duration::from_secs(5), job.run()).await.unwrap();

        assert_eq!(ended, Ended::Cancelled);
        assert!(origin_seen.lock().unwrap()[0].starts_with("get(hr(?p,?v))@hr_in"));
        assert!(control_seen.lock().unwrap()[0].starts_with("nask(added(job7))@control"));
    }

    #[tokio::test]
    async fn run_should_stop_when_the_cancellation_watch_fires() {
        // The control link answers the nask at once: the term is already absent.
        let (control, _) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(parked()),
            Arc::new(control),
            Arc::new(parked()),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        let ended = tokio::time::timeout(Duration::from_secs(5), job.run()).await.unwrap();

        assert_eq!(ended, Ended::Cancelled);
    }

    #[tokio::test]
    async fn run_should_emit_one_term_per_group_key_at_each_tick() {
        let origin = scripted(vec![
            Ok(resolving(&[("p", "bed7"), ("v", "70")])),
            Ok(resolving(&[("p", "bed7"), ("v", "72")])),
            Ok(resolving(&[("p", "bed3"), ("v", "80")])),
        ]);
        let (emitter, emitted) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(origin),
            Arc::new(parked()),
            Arc::new(emitter),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        // One 1-second window elapses, then the job is abandoned.
        let handle = tokio::spawn(job.run());
        tokio::time::sleep(Duration::from_millis(1_400)).await;
        handle.abort();

        let mut terms = emitted.lock().unwrap().clone();
        terms.sort();
        assert_eq!(terms, vec!["tell(mean(bed3,80))@outbox", "tell(mean(bed7,71))@outbox"]);
    }

    #[tokio::test]
    async fn run_should_not_emit_before_the_first_window_elapses() {
        // `tokio::time::interval` fires immediately; `interval_at` must not.
        let origin = scripted(vec![Ok(resolving(&[("p", "bed7"), ("v", "70")]))]);
        let (emitter, emitted) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(origin),
            Arc::new(parked()),
            Arc::new(emitter),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        let handle = tokio::spawn(job.run());
        tokio::time::sleep(Duration::from_millis(300)).await;
        let early = emitted.lock().unwrap().len();
        handle.abort();

        assert_eq!(early, 0, "a window must not flush before it has elapsed");
    }

    #[tokio::test]
    async fn run_should_emit_the_usable_samples_of_a_window_that_had_bad_ones() {
        // A sensor emitting a word must cost its own sample and no more: the
        // good readings beside it still become a mean.
        let origin = scripted(vec![
            Ok(resolving(&[("p", "bed7"), ("v", "70")])),
            Ok(resolving(&[("p", "bed7"), ("v", "sleeping")])),
            Ok(resolving(&[("p", "bed7"), ("v", "72")])),
        ]);
        let (emitter, emitted) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(origin),
            Arc::new(parked()),
            Arc::new(emitter),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        let handle = tokio::spawn(job.run());
        tokio::time::sleep(Duration::from_millis(1_400)).await;
        let terms = emitted.lock().unwrap().clone();
        handle.abort();

        assert_eq!(terms, vec!["tell(mean(bed7,71))@outbox"], "the word must not poison the mean");
    }

    #[tokio::test]
    async fn run_should_not_emit_for_a_window_without_samples() {
        let (emitter, emitted) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(parked()),
            Arc::new(parked()),
            Arc::new(emitter),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        let handle = tokio::spawn(job.run());
        tokio::time::sleep(Duration::from_millis(1_400)).await;
        let count = emitted.lock().unwrap().len();
        handle.abort();

        assert_eq!(count, 0, "a silent window is silent, not a zero");
    }

    #[tokio::test]
    async fn run_should_reset_the_accumulator_between_windows() {
        // Two samples in the first window, none after: the second window emits
        // nothing rather than repeating the first window's mean.
        let origin = scripted(vec![
            Ok(resolving(&[("p", "bed7"), ("v", "70")])),
            Ok(resolving(&[("p", "bed7"), ("v", "72")])),
        ]);
        let (emitter, emitted) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(origin),
            Arc::new(parked()),
            Arc::new(emitter),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        let handle = tokio::spawn(job.run());
        tokio::time::sleep(Duration::from_millis(2_400)).await;
        let count = emitted.lock().unwrap().len();
        handle.abort();

        assert_eq!(count, 1, "the second window must not re-emit the first");
    }

    #[tokio::test]
    async fn run_should_stop_when_the_origin_consumer_gives_up() {
        // A non-transient failure ends the consumer, which must end the job
        // rather than leave it accumulating nothing for ever.
        let origin = scripted(vec![Err(ClientError::Coordination(
            CoordinationError::OpenTerm("hr".into()),
        ))]);
        let job = Job::new(
            directive(&[]),
            Arc::new(origin),
            Arc::new(parked()),
            Arc::new(parked()),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        let ended = tokio::time::timeout(Duration::from_secs(5), job.run()).await.unwrap();

        assert!(matches!(ended, Ended::Failed(reason) if reason.contains("consumer")));
    }

    #[tokio::test]
    async fn run_should_release_the_registration_on_teardown() {
        let (control, control_seen) = recording();
        let job = Job::new(
            directive(&[]),
            Arc::new(parked()),
            Arc::new(control),
            Arc::new(parked()),
            Leaf::atom("control"),
        )
        .with_backoff(instant());

        tokio::time::timeout(Duration::from_secs(5), job.run()).await.unwrap();

        let seen = control_seen.lock().unwrap();
        assert!(
            seen.iter().any(|agent| agent.starts_with("get{500ms}(added(job7))@control")),
            "teardown must reclaim the acknowledgement, got {seen:?}"
        );
    }

    #[test]
    fn sample_buffer_should_be_bounded() {
        // Unbounded would let the client consume the blackboard into a buffer it
        // cannot drain, which is the opposite of backpressure.
        assert!(sample_buffer() > 0);
    }

    #[test]
    fn first_tick_should_be_one_whole_window_away() {
        assert_eq!(first_tick_after(Duration::from_secs(600)), Duration::from_secs(600));
    }
}
