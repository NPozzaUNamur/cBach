//! # Aggregator
//!
//! The top-level orchestrator: it opens the shared links, drains any stale
//! acknowledgements, and runs the control loop.
//!
//! ## Connection budget
//!
//! ```text
//! connections = 2·jobs + 2
//! ```
//!
//! Two per job are forced. The origin `get` is parked for an unbounded time, and
//! the cancellation `nask` is parked for the job's entire life — a shared link
//! would be permanently wedged behind the first of either. The two fixed ones are
//! the control listener and the **shared emitter**.
//!
//! Sharing the emitter is safe where sharing the others is not, and the reason is
//! the head, not the tail: `tell` never suspends, so the emitter's head is one
//! round trip, whereas a shared `ask`/`nask` head is unbounded. That is the same
//! test the bridge applied when it refused to share — and reached the opposite
//! answer, because its shared candidate was a suspending `ask`.
//!
//! ## Startup
//!
//! No job survives a restart, so any `added/1` still on the control blackboard is
//! a lie: a requester's `ask` would confirm a job that does not exist. They are
//! drained before the control loop starts, which assumes `added/1` on that
//! blackboard belongs to this aggregator alone.

use std::sync::Arc;

use cbach_core::model::{
    action::{Action, Primitive},
    agent::Agent,
    term::{Leaf, Term},
    time::TimeSpec,
};
use cbach_client_kit::link::{Link, ReconnectingLink};
use tokio::task::JoinSet;

use crate::config::AggregatorConfig;
use crate::control::{Control, JobStarter};
use crate::job::Job;
use crate::model::directive::{ADDED, Directive};
use crate::model::error::AggregatorError;
use crate::registry::{JobRegistry, Jobs};

/// How long the startup drain waits before concluding nothing is stale.
const DRAIN_TIMEOUT: TimeSpec = TimeSpec::Duration(200);

/// The most stale acknowledgements the startup drain will remove, so a
/// blackboard someone else is filling cannot hold the aggregator hostage.
const DRAIN_LIMIT: usize = 1_024;

/// Turns accepted directives into running jobs.
pub struct Spawner {
    config: AggregatorConfig,
    registry: Arc<Jobs>,
    emitter: Arc<ReconnectingLink>,
}

impl JobStarter for Spawner {
    fn start(&self, directive: Directive) -> Result<(), String> {
        self.registry.claim(&directive.id)?;

        let id = directive.id.clone();
        let registry = Arc::clone(&self.registry);
        let job = Job::new(
            Arc::new(directive),
            Arc::new(ReconnectingLink::new(self.config.service)),
            Arc::new(ReconnectingLink::new(self.config.service)),
            Arc::clone(&self.emitter),
            self.config.control.clone(),
        );

        tokio::spawn(async move {
            let ended = job.run().await;
            println!("{id} ended: {ended:?}");
            registry.release(&id);
        });
        Ok(())
    }
}

/// Runs the control loop and the jobs it starts.
pub struct Aggregator {
    config: AggregatorConfig,
}

impl Aggregator {
    /// Build an aggregator from a validated configuration.
    pub fn new(config: AggregatorConfig) -> Self {
        Self { config }
    }

    /// The configuration this aggregator runs.
    pub fn config(&self) -> &AggregatorConfig {
        &self.config
    }

    /// Drain the acknowledgements of jobs that did not survive a restart.
    ///
    /// # Returns
    ///
    /// How many stale registrations were removed.
    pub async fn drain_stale<L: Link>(link: &L, control: &Leaf) -> usize {
        let template = Term::new(ADDED, vec![cbach_core::model::term::Leaf::var("id")]);
        let agent = Agent::Primitive(Action {
            primitive: Primitive::Get,
            media: template,
            location: Some(control.clone()),
            timing: Some(DRAIN_TIMEOUT),
            multiplicity: 1,
        });

        let mut drained = 0;
        while drained < DRAIN_LIMIT {
            match link.run(agent.clone()).await {
                Ok(_) => drained += 1,
                // A timeout is the expected end: nothing stale is left.
                Err(_) => break,
            }
        }
        drained
    }

    /// Run until the control loop or a job stops.
    ///
    /// # Returns
    ///
    /// Never, in normal operation.
    ///
    /// # Errors
    ///
    /// [`AggregatorError::Task`] if a supervised task panicked or was cancelled.
    pub async fn run(self) -> Result<(), AggregatorError> {
        let control_link = Arc::new(ReconnectingLink::new(self.config.service));
        let emitter = Arc::new(ReconnectingLink::new(self.config.service));

        let stale = Self::drain_stale(&*control_link, &self.config.control).await;
        if stale > 0 {
            println!("drained {stale} stale registration(s)");
        }

        println!(
            "accepting directives on {}@{} (capacity {})",
            self.config.service, self.config.control, self.config.jobs
        );

        let spawner = Arc::new(Spawner {
            config: self.config.clone(),
            registry: Arc::new(Jobs::new(self.config.jobs)),
            emitter,
        });

        let mut tasks = JoinSet::new();
        tasks.spawn(Control::new(control_link, self.config.control.clone(), spawner).run());

        Self::supervise(tasks).await
    }

    // Wait for the supervised tasks. Any of them finishing is abnormal.
    async fn supervise(mut tasks: JoinSet<()>) -> Result<(), AggregatorError> {
        while let Some(outcome) = tasks.join_next().await {
            outcome.map_err(|error| AggregatorError::Task(error.to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    use cbach_core::model::{
        agent_resolving::AgentResolving, coordination_error::CoordinationError,
    };
    use cbach_client_kit::link::MockLink;
    use cbach_rs::ClientError;

    use crate::config::RawConfig;

    fn config() -> AggregatorConfig {
        AggregatorConfig::parse(RawConfig::default()).unwrap()
    }

    #[test]
    fn config_should_expose_what_the_aggregator_runs() {
        let aggregator = Aggregator::new(config());
        assert_eq!(aggregator.config().control, Leaf::atom("control"));
    }

    #[tokio::test]
    async fn supervise_should_return_ok_when_every_task_ends_cleanly() {
        let mut tasks = JoinSet::new();
        tasks.spawn(async {});
        assert_eq!(Aggregator::supervise(tasks).await, Ok(()));
    }

    #[tokio::test]
    async fn supervise_should_report_a_cancelled_task() {
        let mut tasks = JoinSet::new();
        let handle = tasks.spawn(async {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        });
        handle.abort();

        assert!(matches!(
            Aggregator::supervise(tasks).await,
            Err(AggregatorError::Task(_))
        ));
    }

    // A link answering `count` successful gets, then timing out.
    fn draining(count: usize) -> (MockLink, Arc<Mutex<usize>>) {
        let calls = Arc::new(Mutex::new(0usize));
        let counter = Arc::clone(&calls);
        let mut link = MockLink::new();
        link.expect_run().returning(move |_agent| {
            let mut seen = counter.lock().unwrap();
            *seen += 1;
            let answered = *seen <= count;
            Box::pin(async move {
                if answered {
                    Ok(AgentResolving::empty())
                } else {
                    Err(ClientError::Coordination(CoordinationError::Timeout("get".into())))
                }
            })
        });
        (link, calls)
    }

    #[tokio::test]
    async fn drain_stale_should_remove_every_stale_registration() {
        let (link, _) = draining(3);
        let drained = Aggregator::drain_stale(&link, &Leaf::atom("control")).await;
        assert_eq!(drained, 3);
    }

    #[tokio::test]
    async fn drain_stale_should_stop_when_nothing_is_stale() {
        let (link, calls) = draining(0);
        let drained = Aggregator::drain_stale(&link, &Leaf::atom("control")).await;

        assert_eq!(drained, 0);
        assert_eq!(*calls.lock().unwrap(), 1, "one timed get is enough to conclude");
    }

    #[tokio::test]
    async fn drain_stale_should_stop_at_its_limit() {
        // A blackboard someone else keeps filling must not hold startup hostage.
        let (link, _) = draining(usize::MAX);
        let drained = Aggregator::drain_stale(&link, &Leaf::atom("control")).await;
        assert_eq!(drained, DRAIN_LIMIT);
    }
}
