use std::future::Future;
use std::sync::Arc;

use mockall::automock;

use cbach_core::{
    Coordination,
    model::{coordination_error::CoordinationError, time::TimeSpec},
};

use crate::model::{
    action::Action,
    media::Media,
    task::Task,
};
use crate::handler::TaskHandler;
use crate::space::{DefaultBlackboardFactory, Space};
use crate::time::{TimeSource, TokioTimeSource};

#[automock]
pub trait EngineTrait {
    /// Submit an action to the engine and await its coordination result.
    fn send_action(&self, action: Action) -> impl Future<Output = Result<Media, CoordinationError>> + Send;

    /// Suspend for `millis` milliseconds, then succeed. Backs the `wait` agent; it
    /// touches no blackboard.
    fn wait(&self, millis: u64) -> impl Future<Output = ()> + Send;

    /// Clone the engine, sharing the same blackboard so every clone coordinates
    /// over one medium.
    fn clone(&self) -> Self;
}

/// The engine is the service-side implementor of the shared [`Coordination`]
/// contract. It owns a [`TaskHandler`] — in production the service's
/// [`Space`] — and applies each incoming action to it directly.
///
/// There is no task queue or worker pool: `handle_task` is atomic per signature
/// shard and never blocks (a suspending operation parks its response channel
/// rather than the caller), so any number of agents may invoke it concurrently.
/// The engine merely creates the task's response channel, hands the task down, and
/// awaits the channel. Cloning shares the same handler, so every clone coordinates
/// over one medium.
///
/// Routing to a blackboard is *not* the engine's job: it belongs to the `Space`
/// below, where the reactive machinery of later steps (a rule in one blackboard
/// acting on another) can reach it without calling back up through the engine.
pub struct Engine<B>
where
    B: TaskHandler,
{
    blackboard: Arc<B>,
    // The clock, read here to resolve an action's duration into an absolute
    // deadline at reduction, and to back the `wait` agent.
    time: Arc<dyn TimeSource>,
}

impl<B> EngineTrait for Engine<B>
where
    B: TaskHandler + Sync + Send + 'static,
{
    async fn send_action(&self, action: Action) -> Result<Media, CoordinationError> {
        // Resolve the action's duration into an absolute deadline now, at the
        // moment this primitive reduces. A variable timing should have been
        // resolved by the evaluator; if one reaches here it is unbound.
        let deadline = match &action.timing {
            None => None,
            Some(TimeSpec::Duration(ms)) => Some(self.time.now().plus_millis(*ms)),
            Some(TimeSpec::Var(name)) => {
                return Err(CoordinationError::UnboundTime(format!("?{name}")));
            }
        };
        let (task, rx) = Task::timed(action, deadline);
        self.blackboard.handle_task(task);
        rx.await.unwrap_or_else(|error| {
            Err(CoordinationError::ActionFailed(format!("Channel raise error while reading incoming communication. Error message: \"{}\"", error)))
        })
    }

    async fn wait(&self, millis: u64) {
        let deadline = self.time.now().plus_millis(millis);
        self.time.sleep_until(deadline).await;
    }

    fn clone(&self) -> Self {
        Engine { blackboard: Arc::clone(&self.blackboard), time: Arc::clone(&self.time) }
    }
}

impl<B> Coordination for Engine<B>
where
    B: TaskHandler + Sync + Send + 'static,
{
    fn execute(&self, action: Action) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.send_action(action)
    }
}

/// Instantiate an engine over a fresh [`Space`]: the service's set of blackboards,
/// holding the default and registry blackboards to begin with.
///
/// Agents coordinate by calling the [`Coordination`] primitives on the returned
/// engine (or any [`clone`](Engine::clone) of it); each call is routed to the
/// blackboard its action names, or to the default blackboard when it names none.
pub fn create_engine() -> Engine<Space<DefaultBlackboardFactory>> {
    // One time source, shared by the engine (deadline resolution, `wait`) and the
    // blackboards it builds through the factory (expiry and timeout timers).
    let time: Arc<dyn TimeSource> = Arc::new(TokioTimeSource::new());
    let factory = DefaultBlackboardFactory::new(Arc::clone(&time));
    Engine {
        blackboard: Arc::new(Space::new(factory)),
        time,
    }
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use tokio::task;
    use tokio::time::timeout;

    use super::*;
    use crate::model::action::Action;
    use crate::model::task::Task;
    use cbach_core::Coordination;
    use crate::handler::MockTaskHandler;

    /// Build an engine over the given blackboard mock. `send_action` only touches
    /// the blackboard, which answers (or parks) the task on its response channel.
    fn engine_with_blackboard(blackboard: MockTaskHandler) -> Engine<MockTaskHandler> {
        Engine {
            blackboard: Arc::new(blackboard),
            time: Arc::new(crate::time::ManualTimeSource::new()),
        }
    }

    /// A blackboard mock whose `handle_task` answers every task by echoing the
    /// action's media as a successful result.
    fn echoing_blackboard() -> MockTaskHandler {
        let mut blackboard = MockTaskHandler::default();
        blackboard.expect_handle_task().returning(|task: Task| {
            let _ = task.res_chanel.send(Ok(task.action.media));
        });
        blackboard
    }

    #[tokio::test]
    async fn engine_should_answer_resolved_action() {
        let engine = engine_with_blackboard(echoing_blackboard());

        assert_eq!(engine.send_action(Action::tell("ok".into())).await, Ok("ok".into()));
        assert_eq!(engine.send_action(Action::tell("ko".into())).await, Ok("ko".into()));
    }

    #[tokio::test]
    async fn engine_should_resolve_a_duration_into_a_deadline() {
        use cbach_core::model::time::TimeSpec;
        // The echoing mock ignores the deadline, but resolving it exercises the
        // clock read on the timed path.
        let engine = engine_with_blackboard(echoing_blackboard());
        let action = Action::tell("t".into()).timed(TimeSpec::millis(50));
        assert_eq!(engine.send_action(action).await, Ok("t".into()));
    }

    #[tokio::test]
    async fn engine_should_reject_an_unbound_time_variable() {
        use cbach_core::model::time::TimeSpec;
        let engine = engine_with_blackboard(echoing_blackboard());
        let action = Action::tell("t".into()).timed(TimeSpec::var("d"));
        assert!(matches!(
            engine.send_action(action).await,
            Err(CoordinationError::UnboundTime(_))
        ));
    }

    #[tokio::test]
    async fn engine_wait_should_complete_when_the_clock_advances() {
        let clock = Arc::new(crate::time::ManualTimeSource::new());
        let engine = Engine {
            blackboard: Arc::new(echoing_blackboard()),
            time: Arc::clone(&clock) as Arc<dyn TimeSource>,
        };

        let waker = {
            let c = Arc::clone(&clock);
            tokio::spawn(async move {
                tokio::task::yield_now().await;
                c.advance(100);
            })
        };
        engine.wait(100).await;
        waker.await.unwrap();
    }

    #[tokio::test]
    async fn engine_should_propagate_blackboard_error() {
        let mut blackboard = MockTaskHandler::default();
        blackboard.expect_handle_task().times(1).return_once(|task: Task| {
            let _ = task.res_chanel.send(Err(CoordinationError::UnspecifiedError("Testing error".into())));
        });

        let engine = engine_with_blackboard(blackboard);

        match engine.send_action(Action::ask("token".into())).await {
            Ok(res) => panic!("Expected an error, but got: {}", res),
            Err(err) => assert!(matches!(err, CoordinationError::UnspecifiedError(_)), "Expected an unspecified error"),
        }
    }

    #[tokio::test]
    async fn engine_should_map_dropped_channel_to_action_failed() {
        let mut blackboard = MockTaskHandler::default();
        // Drop the response channel without answering — simulates a lost responder.
        blackboard.expect_handle_task().times(1).return_once(|task: Task| {
            drop(task.res_chanel);
        });

        let engine = engine_with_blackboard(blackboard);

        match engine.send_action(Action::ask("token".into())).await {
            Ok(res) => panic!("Expected an error, but got: {}", res),
            Err(err) => assert!(matches!(err, CoordinationError::ActionFailed(_)), "Expected a channel error"),
        }
    }

    #[tokio::test]
    async fn engine_should_allow_direct_tell() {
        let engine = engine_with_blackboard(echoing_blackboard());
        assert!(engine.tell("token".into()).await.is_ok(), "Error while sending event");
    }

    #[tokio::test]
    async fn engine_should_allow_direct_ask() {
        let engine = engine_with_blackboard(echoing_blackboard());
        assert!(engine.ask("token".into()).await.is_ok(), "Error while sending event");
    }

    #[tokio::test]
    async fn engine_should_allow_direct_get() {
        let engine = engine_with_blackboard(echoing_blackboard());
        assert!(engine.get("token".into()).await.is_ok(), "Error while sending event");
    }

    #[tokio::test]
    async fn engine_should_allow_direct_nask() {
        let engine = engine_with_blackboard(echoing_blackboard());
        assert!(engine.nask("token".into()).await.is_ok(), "Error while sending event");
    }

    // Integration tests over the real engine
    #[tokio::test]
    async fn engine_should_share_state_with_his_clone() {
        let engine = create_engine();
        let cloned_engine = engine.clone();

        assert!(cloned_engine.send_action(Action::tell("token".into())).await.is_ok());
        assert!(engine.send_action(Action::ask("token".into())).await.is_ok());
    }

    #[tokio::test]
    async fn engine_should_be_accessible_by_multiple_threads() {
        let engine = create_engine();

        let cloned_engine = engine.clone();
        let task_ask = task::spawn(async move {
            loop {
                let result = cloned_engine.send_action(Action::ask("token".into())).await;
                match result {
                    Ok(_) => break,
                    Err(_) => panic!("Error while sending event"),
                }
            }
        });

        let cloned_engine = engine.clone();
        let task_tell = task::spawn(async move {
            let _result = cloned_engine.send_action(Action::tell("token".into())).await;
        });

        assert!(timeout(Duration::from_secs(5), task_tell).await.is_ok());
        assert!(timeout(Duration::from_secs(5), task_ask).await.is_ok());
    }
}
