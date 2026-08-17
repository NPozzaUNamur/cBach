//! # Agent Evaluator
//!
//! Reduces a composed [`Agent`] to an [`AgentResolving`] — the **variable
//! bindings** accumulated across the agent — by driving the Bach operator
//! semantics on top of the engine's atomic primitive resolution.
//!
//! The [`Engine`](crate::engine::Engine) resolves a *single* primitive against
//! the blackboard; the evaluator sits above it, threading a **substitution**
//! (variable → atom) through the composition:
//!
//! - `Primitive(action)` → substitute the known bindings into the template,
//!   resolve it, then (for `ask`/`get`) bind the template's variables from the
//!   matched ground term.
//! - `Seq(l, r)` → resolve `l`, then resolve `r` *under `l`'s bindings* — this is
//!   the cross-primitive join (`ask(city(?c)) ; get(heat(?c, ?t))`).
//! - `Par(l, r)` → resolve both concurrently from the incoming bindings; the
//!   results are unioned, and a variable bound differently by the two branches is
//!   a [`CoordinationError::Conflict`] (parallel branches use distinct variables).
//! - `Choice(l, r)` → race both; the first to succeed commits its bindings.
//!
//! The evaluator depends on [`EngineTrait`] rather than a concrete engine, so a
//! primitive may be resolved against a local blackboard or — across the
//! cloud–fog–edge continuum — a remote node behind the same interface.
//!
//! ## Example
//!
//! ```rust
//! use cbach_engine::engine::create_engine;
//! use cbach_engine::evaluator::{AgentEvaluator, Evaluator};
//! use cbach_core::model::{agent::Agent, action::Action, agent_resolving::AgentResolving};
//!
//! let evaluator = Evaluator::new(create_engine());
//! // tell(a) ; ask(a) — no variables, so the resolving is empty.
//! let agent = Agent::Seq(
//!     Box::new(Agent::Primitive(Action::tell("a".into()))),
//!     Box::new(Agent::Primitive(Action::ask("a".into()))),
//! );
//! let runtime = tokio::runtime::Runtime::new().unwrap();
//! assert_eq!(runtime.block_on(evaluator.evaluate(agent)), Ok(AgentResolving::empty()));
//! ```

use std::future::Future;
use std::pin::Pin;

use mockall::automock;

use cbach_core::model::{
    action::Action,
    agent::Agent,
    agent_resolving::AgentResolving,
    coordination_error::CoordinationError,
    matching::{apply, apply_leaf, match_into, Bindings},
    term::Leaf,
    time::TimeSpec,
};

use crate::engine::EngineTrait;

/// Reduces a composed [`Agent`] to its [`AgentResolving`] result.
#[automock]
pub trait AgentEvaluator {
    /// Evaluate `agent`, returning its [`AgentResolving`] (variable bindings) or
    /// the first [`CoordinationError`] that aborts it.
    fn evaluate(
        &self,
        agent: Agent,
    ) -> impl Future<Output = Result<AgentResolving, CoordinationError>> + Send;
}

/// The production agent evaluator, backed by an [`EngineTrait`] for primitive
/// resolution.
///
/// ### Example
///
/// ```rust
/// use cbach_engine::engine::create_engine;
/// use cbach_engine::evaluator::Evaluator;
///
/// let _evaluator = Evaluator::new(create_engine());
/// ```
pub struct Evaluator<E>
where
    E: EngineTrait,
{
    engine: E,
}

impl<E> Evaluator<E>
where
    E: EngineTrait + Sync + Send,
{
    /// Build an evaluator over `engine`.
    pub fn new(engine: E) -> Self {
        Self { engine }
    }
}

impl<E> AgentEvaluator for Evaluator<E>
where
    E: EngineTrait + Sync + Send,
{
    fn evaluate(
        &self,
        agent: Agent,
    ) -> impl Future<Output = Result<AgentResolving, CoordinationError>> + Send {
        async move {
            let bindings = evaluate_agent(&self.engine, agent, Bindings::new()).await?;
            Ok(AgentResolving::new(bindings))
        }
    }
}

// The boxed, recursive evaluation future. Boxing is required because the agent
// tree is recursive, so the future type would otherwise be infinitely sized.
type Resolving<'a> =
    Pin<Box<dyn Future<Output = Result<Bindings, CoordinationError>> + Send + 'a>>;

// Resolve a time value through the bindings: a bound variable becomes the
// integer-millisecond duration it names; an unbound one (or a non-integer value)
// stays a variable, to be rejected as unbound.
fn resolve_time(timing: &TimeSpec, bindings: &Bindings) -> TimeSpec {
    match timing {
        TimeSpec::Duration(ms) => TimeSpec::Duration(*ms),
        TimeSpec::Var(name) => match bindings.get(name).and_then(|value| value.parse::<u64>().ok()) {
            Some(ms) => TimeSpec::Duration(ms),
            None => TimeSpec::Var(name.clone()),
        },
    }
}

// Substitute the known bindings into an action's template, its location, and its
// timing: all three are consumers of the same substitution.
fn substitute(action: &Action, bindings: &Bindings) -> Action {
    Action {
        primitive: action.primitive,
        media: apply(&action.media, bindings),
        location: action.location.as_ref().map(|leaf| apply_leaf(leaf, bindings)),
        timing: action.timing.as_ref().map(|timing| resolve_time(timing, bindings)),
        multiplicity: action.multiplicity,
    }
}

// A location is consumed, never produced: no primitive can bind it, so one still
// open after substitution can never become ground and is an error rather than a
// suspension.
fn check_ground_location(action: &Action) -> Result<(), CoordinationError> {
    match &action.location {
        Some(Leaf::Var(name)) => Err(CoordinationError::UnboundLocation(format!(
            "?{name} in {action}: a location cannot be bound by the primitive that carries it"
        ))),
        _ => Ok(()),
    }
}

// A time value is likewise consumed, never produced: an unbound one is an error.
fn check_ground_time(action: &Action) -> Result<(), CoordinationError> {
    match &action.timing {
        Some(TimeSpec::Var(name)) => Err(CoordinationError::UnboundTime(format!(
            "?{name} in {action}: a time value cannot be bound by the primitive that carries it"
        ))),
        _ => Ok(()),
    }
}

// Union two substitutions that were extended independently from the same
// incoming bindings; a variable bound to different values in each is a conflict.
fn merge_distinct(mut left: Bindings, right: Bindings) -> Result<Bindings, CoordinationError> {
    for (var, value) in right {
        match left.get(&var) {
            Some(existing) if *existing != value => {
                return Err(CoordinationError::Conflict(format!(
                    "?{var} bound to both {existing} and {value} in parallel branches"
                )));
            }
            _ => {
                left.insert(var, value);
            }
        }
    }
    Ok(left)
}

// Reduce `agent` against `engine` under `bindings`, returning the extended
// bindings. Recurses on the composition operators.
fn evaluate_agent<E>(engine: &E, agent: Agent, mut bindings: Bindings) -> Resolving<'_>
where
    E: EngineTrait + Sync + Send,
{
    Box::pin(async move {
        match agent {
            // A primitive: substitute, resolve, then bind from the match (ask/get).
            Agent::Primitive(action) => {
                let action = substitute(&action, &bindings);
                check_ground_location(&action)?;
                check_ground_time(&action)?;
                let binds = action.primitive.binds();
                let template = action.media.clone();
                let ground = engine.send_action(action).await?;
                if binds {
                    // The ground matched the template, so this always succeeds and
                    // extends `bindings` with the newly resolved variables.
                    match_into(&template, &ground, &mut bindings);
                }
                Ok(bindings)
            }
            // Wait: suspend for the (resolved) duration, then succeed, binding
            // nothing. It touches no blackboard.
            Agent::Wait(timing) => {
                match resolve_time(&timing, &bindings) {
                    TimeSpec::Duration(ms) => {
                        engine.wait(ms).await;
                        Ok(bindings)
                    }
                    TimeSpec::Var(name) => Err(CoordinationError::UnboundTime(format!(
                        "?{name} in wait: a time value cannot be bound by the primitive that carries it"
                    ))),
                }
            }
            // Sequence: thread the left's bindings into the right (the join).
            Agent::Seq(left, right) => {
                let bindings = evaluate_agent(engine, *left, bindings).await?;
                evaluate_agent(engine, *right, bindings).await
            }
            // Parallel: interleaving semantics — both branches run to completion
            // even if one fails, then a failure in either aborts and only two
            // successes are merged. `join!` (not `try_join!`) is what lets the
            // surviving branch reach its own termination before the failure surfaces.
            Agent::Par(left, right) => {
                let (left_res, right_res) = tokio::join!(
                    evaluate_agent(engine, *left, bindings.clone()),
                    evaluate_agent(engine, *right, bindings),
                );
                merge_distinct(left_res?, right_res?)
            }
            // Choice: race both; the first success commits its bindings, the loser
            // is dropped (cancelled). A branch that errors yields to the other.
            Agent::Choice(left, right) => {
                let mut left = evaluate_agent(engine, *left, bindings.clone());
                let mut right = evaluate_agent(engine, *right, bindings);
                tokio::select! {
                    result = &mut left => match result {
                        Ok(binds) => Ok(binds),
                        Err(_) => right.await,
                    },
                    result = &mut right => match result {
                        Ok(binds) => Ok(binds),
                        Err(_) => left.await,
                    },
                }
            }
        }
    })
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use tokio::time::timeout;

    use super::*;
    use crate::engine::{create_engine, MockEngineTrait};
    use cbach_core::model::action::{Action, Primitive};
    use cbach_core::model::media::Media;
    use cbach_core::model::term::Leaf;

    // An `Agent::Primitive(Action::tell(token))`.
    fn tell(token: &str) -> Agent {
        Agent::Primitive(Action::tell(token.into()))
    }

    // Extract the media carried by any action.
    fn media_of(action: Action) -> Media {
        action.media
    }

    // A ready future of a coordination result, typed as the engine's boxed
    // return so match arms unify.
    fn ready(
        result: Result<Media, CoordinationError>,
    ) -> Pin<Box<dyn Future<Output = Result<Media, CoordinationError>> + Send>> {
        Box::pin(async move { result })
    }

    // A mock engine that answers every primitive by echoing its media.
    fn echoing_engine() -> MockEngineTrait {
        let mut engine = MockEngineTrait::default();
        engine
            .expect_send_action()
            .returning(|action: Action| ready(Ok(media_of(action))));
        engine
    }

    // --- timing (timeout as failure, wait, time variables) ---

    use cbach_core::model::time::TimeSpec;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    // A mock engine that fails a timed primitive with `Timeout` and echoes an
    // untimed one — a stand-in for the blackboard timing out a suspended op.
    fn timing_out_engine() -> MockEngineTrait {
        let mut engine = MockEngineTrait::default();
        engine.expect_send_action().returning(|action: Action| {
            if action.timing.is_some() {
                ready(Err(CoordinationError::Timeout("timed out".into())))
            } else {
                ready(Ok(media_of(action)))
            }
        });
        engine
    }

    #[test]
    fn resolve_time_should_bind_a_time_variable_from_the_substitution() {
        let mut bindings = Bindings::new();
        bindings.insert("d".into(), "100".into());
        assert_eq!(resolve_time(&TimeSpec::var("d"), &bindings), TimeSpec::Duration(100));
    }

    #[test]
    fn resolve_time_should_leave_an_unbound_time_variable_open() {
        assert_eq!(resolve_time(&TimeSpec::var("d"), &Bindings::new()), TimeSpec::var("d"));
    }

    #[test]
    fn check_ground_time_should_reject_an_open_time() {
        let action = Action::ask("t".into()).timed(TimeSpec::var("d"));
        assert!(matches!(
            check_ground_time(&action),
            Err(CoordinationError::UnboundTime(_))
        ));
    }

    #[tokio::test]
    async fn evaluator_should_fail_a_timed_out_primitive() {
        let evaluator = Evaluator::new(timing_out_engine());
        let agent = Agent::Primitive(Action::ask("x".into()).timed(TimeSpec::millis(5)));
        assert!(matches!(
            evaluator.evaluate(agent).await,
            Err(CoordinationError::Timeout(_))
        ));
    }

    #[tokio::test]
    async fn seq_should_abort_when_the_first_primitive_times_out() {
        let evaluator = Evaluator::new(timing_out_engine());
        // ask{5ms}(x) ; tell(b) — the timeout aborts the sequence; tell never runs.
        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::ask("x".into()).timed(TimeSpec::millis(5)))),
            Box::new(tell("b")),
        );
        assert!(matches!(
            evaluator.evaluate(agent).await,
            Err(CoordinationError::Timeout(_))
        ));
    }

    #[tokio::test]
    async fn par_should_run_the_sibling_to_completion_when_a_branch_times_out() {
        // The sibling's `tell` must still reach the engine even though the whole
        // parallel fails — the interleaving semantics the `join!` fix restores.
        let ran = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&ran);
        let mut engine = MockEngineTrait::default();
        engine.expect_send_action().returning(move |action: Action| {
            if action.timing.is_some() {
                ready(Err(CoordinationError::Timeout("timed out".into())))
            } else {
                counter.fetch_add(1, Ordering::SeqCst);
                ready(Ok(media_of(action)))
            }
        });

        let evaluator = Evaluator::new(engine);
        let agent = Agent::Par(
            Box::new(Agent::Primitive(Action::ask("x".into()).timed(TimeSpec::millis(5)))),
            Box::new(tell("b")),
        );
        assert!(matches!(
            evaluator.evaluate(agent).await,
            Err(CoordinationError::Timeout(_))
        ));
        assert_eq!(ran.load(Ordering::SeqCst), 1, "the sibling must have run");
    }

    #[tokio::test]
    async fn choice_should_commit_the_sibling_when_a_branch_times_out() {
        // (ask{5ms}(x) ; B) + C — the left branch times out and yields to C.
        let evaluator = Evaluator::new(timing_out_engine());
        let agent = Agent::Choice(
            Box::new(Agent::Seq(
                Box::new(Agent::Primitive(Action::ask("x".into()).timed(TimeSpec::millis(5)))),
                Box::new(tell("b")),
            )),
            Box::new(tell("c")),
        );
        assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
    }

    // A mock engine whose `wait` returns immediately and whose primitives echo.
    fn waiting_engine() -> MockEngineTrait {
        let mut engine = MockEngineTrait::default();
        engine.expect_wait().returning(|_ms: u64| Box::pin(async {}));
        engine.expect_send_action().returning(|action: Action| ready(Ok(media_of(action))));
        engine
    }

    #[tokio::test]
    async fn wait_should_succeed_binding_nothing() {
        let evaluator = Evaluator::new(waiting_engine());
        let agent = Agent::Wait(TimeSpec::millis(5));
        assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn wait_should_compose_before_a_primitive() {
        // wait(5ms) ; tell(a) — the tell runs after the wait.
        let evaluator = Evaluator::new(waiting_engine());
        let agent = Agent::Seq(Box::new(Agent::Wait(TimeSpec::millis(5))), Box::new(tell("a")));
        assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn evaluator_should_fail_on_an_unbound_primitive_time() {
        let evaluator = Evaluator::new(echoing_engine());
        let agent = Agent::Primitive(Action::tell("t".into()).timed(TimeSpec::var("d")));
        assert!(matches!(
            evaluator.evaluate(agent).await,
            Err(CoordinationError::UnboundTime(_))
        ));
    }

    #[tokio::test]
    async fn evaluator_should_fail_on_an_unbound_wait_time() {
        let evaluator = Evaluator::new(waiting_engine());
        let agent = Agent::Wait(TimeSpec::var("d"));
        assert!(matches!(
            evaluator.evaluate(agent).await,
            Err(CoordinationError::UnboundTime(_))
        ));
    }

    #[tokio::test]
    async fn evaluator_should_resolve_a_time_variable_bound_by_an_earlier_primitive() {
        // get(config(?d)) binds ?d to "100"; the following ask{?d}(x) must reach the
        // engine already resolved to a 100 ms duration.
        let mut engine = MockEngineTrait::default();
        engine.expect_send_action().returning(|action: Action| match action.primitive {
            Primitive::Get => ready(Ok(Media::new("config", vec![Leaf::atom("100")]))),
            _ => {
                assert_eq!(action.timing, Some(TimeSpec::Duration(100)));
                ready(Ok(media_of(action)))
            }
        });

        let evaluator = Evaluator::new(engine);
        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::get(Media::new("config", vec![Leaf::var("d")])))),
            Box::new(Agent::Primitive(Action::ask("x".into()).timed(TimeSpec::var("d")))),
        );
        assert!(evaluator.evaluate(agent).await.is_ok());
    }

    // --- location (the blackboard a primitive targets) ---

    #[test]
    fn substitute_should_leave_an_absent_location_absent() {
        let action = substitute(&Action::tell("t".into()), &Bindings::new());
        assert_eq!(action.location, None);
    }

    #[test]
    fn substitute_should_preserve_the_multiplicity() {
        let action = substitute(&Action::get("t".into()).dense(3), &Bindings::new());
        assert_eq!(action.multiplicity, 3);
    }

    #[test]
    fn substitute_should_bind_a_location_variable_from_the_substitution() {
        let mut bindings = Bindings::new();
        bindings.insert("bb".into(), "zone_a".into());
        let action = substitute(&Action::get_at("t".into(), Leaf::var("bb")), &bindings);
        assert_eq!(action.location, Some(Leaf::atom("zone_a")));
    }

    #[test]
    fn substitute_should_leave_an_unbound_location_variable_open() {
        let action = substitute(&Action::get_at("t".into(), Leaf::var("bb")), &Bindings::new());
        assert_eq!(action.location, Some(Leaf::var("bb")));
    }

    #[test]
    fn check_ground_location_should_reject_an_open_location() {
        let action = Action::get_at("t".into(), Leaf::var("bb"));
        assert!(matches!(
            check_ground_location(&action),
            Err(CoordinationError::UnboundLocation(_))
        ));
    }

    #[test]
    fn check_ground_location_should_accept_a_ground_or_absent_location() {
        assert!(check_ground_location(&Action::get("t".into())).is_ok());
        assert!(check_ground_location(&Action::get_at("t".into(), Leaf::atom("zone_a"))).is_ok());
    }

    #[tokio::test]
    async fn evaluator_should_fail_a_primitive_whose_location_is_unbound() {
        // ?bb is never bound by anything: a location is consumed, never produced.
        let evaluator = Evaluator::new(echoing_engine());
        let agent = Agent::Primitive(Action::tell_at("t".into(), Leaf::var("bb")));
        assert!(matches!(
            evaluator.evaluate(agent).await,
            Err(CoordinationError::UnboundLocation(_))
        ));
    }

    #[tokio::test]
    async fn evaluator_should_resolve_a_location_variable_bound_by_an_earlier_primitive() {
        // get(zone(?bb)) binds ?bb to zone_a, which then names the blackboard of
        // the following tell — the location flows from an earlier primitive.
        let mut engine = MockEngineTrait::default();
        engine.expect_send_action().returning(|action: Action| match action.primitive {
            Primitive::Get => ready(Ok(Media::new("zone", vec![Leaf::atom("zone_a")]))),
            _ => {
                assert_eq!(action.location, Some(Leaf::atom("zone_a")));
                ready(Ok(media_of(action)))
            }
        });

        let evaluator = Evaluator::new(engine);
        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::get(Media::new("zone", vec![Leaf::var("bb")])))),
            Box::new(Agent::Primitive(Action::tell_at("t".into(), Leaf::var("bb")))),
        );
        assert!(evaluator.evaluate(agent).await.is_ok());
    }

    // --- merge_distinct (parallel union) ---

    #[test]
    fn merge_distinct_should_union_disjoint_bindings() {
        let mut left = Bindings::new();
        left.insert("a".into(), "1".into());
        let mut right = Bindings::new();
        right.insert("b".into(), "2".into());
        let merged = merge_distinct(left, right).unwrap();
        assert_eq!(merged.get("a").map(AsRef::as_ref), Some("1"));
        assert_eq!(merged.get("b").map(AsRef::as_ref), Some("2"));
    }

    #[test]
    fn merge_distinct_should_reject_a_conflicting_binding() {
        let mut left = Bindings::new();
        left.insert("x".into(), "1".into());
        let mut right = Bindings::new();
        right.insert("x".into(), "2".into());
        assert!(matches!(merge_distinct(left, right), Err(CoordinationError::Conflict(_))));
    }

    // --- evaluation over a mock engine (no variables → empty bindings) ---

    #[tokio::test]
    async fn evaluator_should_resolve_a_primitive_to_empty_bindings() {
        let evaluator = Evaluator::new(echoing_engine());
        assert_eq!(evaluator.evaluate(tell("token")).await, Ok(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn evaluator_should_resolve_a_parallel_to_empty_bindings() {
        let evaluator = Evaluator::new(echoing_engine());
        let agent = Agent::Par(Box::new(tell("a")), Box::new(tell("b")));
        assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn evaluator_should_commit_choice_to_a_succeeding_branch() {
        let evaluator = Evaluator::new(echoing_engine());
        let agent = Agent::Choice(Box::new(tell("a")), Box::new(tell("b")));
        assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn evaluator_should_choose_the_surviving_branch_when_one_errors() {
        // The `get` branch errors; choice must yield the `tell` branch's result.
        let mut engine = MockEngineTrait::default();
        engine.expect_send_action().returning(|action: Action| match action.primitive {
            Primitive::Get => ready(Err(CoordinationError::UnspecifiedError("dead".into()))),
            _ => ready(Ok(media_of(action))),
        });

        let evaluator = Evaluator::new(engine);
        let agent = Agent::Choice(
            Box::new(Agent::Primitive(Action::get("a".into()))),
            Box::new(tell("b")),
        );
        assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn evaluator_should_commit_to_the_surviving_branch_when_the_right_errors() {
        // Mirror with the failing branch on the right, so the `select!` arm that
        // yields to the *left* is exercised regardless of poll order.
        for _ in 0..50 {
            let mut engine = MockEngineTrait::default();
            engine.expect_send_action().returning(|action: Action| match action.primitive {
                Primitive::Get => ready(Err(CoordinationError::UnspecifiedError("dead".into()))),
                _ => ready(Ok(media_of(action))),
            });

            let evaluator = Evaluator::new(engine);
            let agent = Agent::Choice(
                Box::new(tell("b")),
                Box::new(Agent::Primitive(Action::get("a".into()))),
            );
            assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
        }
    }

    #[tokio::test]
    async fn evaluator_should_short_circuit_sequence_on_left_failure() {
        // The left primitive fails, so the engine is hit exactly once.
        let mut engine = MockEngineTrait::default();
        engine
            .expect_send_action()
            .times(1)
            .returning(|_action: Action| ready(Err(CoordinationError::UnspecifiedError("boom".into()))));

        let evaluator = Evaluator::new(engine);
        let agent = Agent::Seq(Box::new(tell("a")), Box::new(tell("b")));
        assert!(evaluator.evaluate(agent).await.is_err());
    }

    // --- integration over the real engine (binding) ---

    #[tokio::test]
    async fn evaluator_should_resolve_a_real_sequence_to_empty_bindings() {
        let evaluator = Evaluator::new(create_engine());
        // tell(a) ; ask(a) — no variables.
        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::tell("a".into()))),
            Box::new(Agent::Primitive(Action::ask("a".into()))),
        );
        assert_eq!(evaluator.evaluate(agent).await, Ok(AgentResolving::empty()));
    }

    #[tokio::test]
    async fn evaluator_should_bind_a_variable_across_a_sequence() {
        let evaluator = Evaluator::new(create_engine());
        // tell(city(namur)) ; ask(city(?c))  ⟶  {c -> namur}
        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::tell(Media::new("city", vec![Leaf::atom("namur")])))),
            Box::new(Agent::Primitive(Action::ask(Media::new("city", vec![Leaf::var("c")])))),
        );
        let resolving = evaluator.evaluate(agent).await.unwrap();
        assert_eq!(resolving.get("c"), Some("namur"));
    }

    #[tokio::test]
    async fn evaluator_should_thread_bindings_into_a_join() {
        let evaluator = Evaluator::new(create_engine());
        // tell(city(namur)) ; tell(heat(namur,20)) ; ask(city(?c)) ; get(heat(?c,?t))
        //   ⟶  {c -> namur, t -> 20}
        let tell_city =
            Agent::Primitive(Action::tell(Media::new("city", vec![Leaf::atom("namur")])));
        let tell_heat = Agent::Primitive(Action::tell(Media::new(
            "heat",
            vec![Leaf::atom("namur"), Leaf::atom("20")],
        )));
        let ask_city = Agent::Primitive(Action::ask(Media::new("city", vec![Leaf::var("c")])));
        let get_heat = Agent::Primitive(Action::get(Media::new(
            "heat",
            vec![Leaf::var("c"), Leaf::var("t")],
        )));
        let agent = Agent::Seq(
            Box::new(tell_city),
            Box::new(Agent::Seq(
                Box::new(tell_heat),
                Box::new(Agent::Seq(Box::new(ask_city), Box::new(get_heat))),
            )),
        );

        let resolving = evaluator.evaluate(agent).await.unwrap();
        assert_eq!(resolving.get("c"), Some("namur"));
        assert_eq!(resolving.get("t"), Some("20"));
    }

    // Build a right-associative sequence of primitives.
    fn seq_all(actions: Vec<Action>) -> Agent {
        let mut iter = actions.into_iter().rev();
        let mut agent = Agent::Primitive(iter.next().expect("at least one action"));
        for action in iter {
            agent = Agent::Seq(Box::new(Agent::Primitive(action)), Box::new(agent));
        }
        agent
    }

    fn term(functor: &str, args: Vec<Leaf>) -> Media {
        Media::new(functor, args)
    }

    #[tokio::test]
    async fn evaluator_should_tell_a_term_closed_by_substitution() {
        let evaluator = Evaluator::new(create_engine());
        // tell(city(namur)) ; ask(city(?c)) ; tell(visited(?c)) ; ask(visited(?v))
        // The third primitive tells visited(?c) — open until ?c is bound to namur.
        let agent = seq_all(vec![
            Action::tell(term("city", vec![Leaf::atom("namur")])),
            Action::ask(term("city", vec![Leaf::var("c")])),
            Action::tell(term("visited", vec![Leaf::var("c")])),
            Action::ask(term("visited", vec![Leaf::var("v")])),
        ]);
        let res = evaluator.evaluate(agent).await.unwrap();
        assert_eq!(res.get("c"), Some("namur"));
        assert_eq!(res.get("v"), Some("namur"));
    }

    #[tokio::test]
    async fn evaluator_should_apply_substitution_to_a_nask() {
        let evaluator = Evaluator::new(create_engine());
        // tell(city(namur)) ; ask(city(?c)) ; nask(temp(?c)) → {c -> namur}
        // The nask checks absence of temp(namur) and binds nothing.
        let agent = seq_all(vec![
            Action::tell(term("city", vec![Leaf::atom("namur")])),
            Action::ask(term("city", vec![Leaf::var("c")])),
            Action::nask(term("temp", vec![Leaf::var("c")])),
        ]);
        let res = evaluator.evaluate(agent).await.unwrap();
        assert_eq!(res.get("c"), Some("namur"));
        assert_eq!(res.bindings.len(), 1);
    }

    #[tokio::test]
    async fn evaluator_should_conflict_on_parallel_clashing_bindings() {
        let evaluator = Evaluator::new(create_engine());
        // tell(a(1)) ; tell(b(2)) ; ( ask(a(?x)) || ask(b(?x)) ) → x=1 vs x=2 → Conflict
        let par = Agent::Par(
            Box::new(Agent::Primitive(Action::ask(term("a", vec![Leaf::var("x")])))),
            Box::new(Agent::Primitive(Action::ask(term("b", vec![Leaf::var("x")])))),
        );
        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::tell(term("a", vec![Leaf::atom("1")])))),
            Box::new(Agent::Seq(
                Box::new(Agent::Primitive(Action::tell(term("b", vec![Leaf::atom("2")])))),
                Box::new(par),
            )),
        );
        assert!(matches!(
            evaluator.evaluate(agent).await,
            Err(CoordinationError::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn evaluator_should_commit_choice_when_the_losing_branch_suspends() {
        // get(absent) suspends forever; tell(b) commits. Exercises the real bucket
        // eviction: the cancelled get must not deadlock the choice.
        let evaluator = Evaluator::new(create_engine());
        let agent = Agent::Choice(
            Box::new(Agent::Primitive(Action::get("absent".into()))),
            Box::new(Agent::Primitive(Action::tell("b".into()))),
        );
        let resolving = timeout(Duration::from_secs(5), evaluator.evaluate(agent)).await;
        assert_eq!(resolving.unwrap(), Ok(AgentResolving::empty()));
    }
}
