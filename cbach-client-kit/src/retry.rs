//! # Retry
//!
//! Running one agent on a [`Link`] until the link cooperates.
//!
//! The distinction that matters is between a failure of the **link** and an
//! answer from the **service**. A service that is down, or a connection that
//! broke mid-request, will behave differently if asked again; a coordination
//! failure or a protocol disagreement will not, and re-running it would spin
//! forever on the same outcome. [`is_transient`] draws that line, and these two
//! functions are what act on it.
//!
//! ## Example
//!
//! ```no_run
//! use cbach_client_kit::{backoff::Backoff, link::ReconnectingLink, retry::attempt};
//! use cbach_rs::builder::tell;
//!
//! # async fn run() -> Result<(), cbach_rs::ClientError> {
//! let link = ReconnectingLink::new("127.0.0.1:2138".parse().unwrap());
//! let mut backoff = Backoff::default();
//! attempt(&link, tell("token"), &mut backoff).await?;
//! # Ok(())
//! # }
//! ```

use std::time::Instant;

use cbach_core::model::{agent::Agent, agent_resolving::AgentResolving};
use cbach_rs::ClientError;

use crate::backoff::Backoff;
use crate::link::{Link, is_transient};

/// Run `agent`, retrying transient failures until one succeeds.
///
/// Never gives up on a link that is merely down — waiting is usually the right
/// policy for a client whose work is not urgent and whose data is safe where it
/// is. When it is not, use [`attempt_until`].
///
/// # Arguments
///
/// - `link`: the connection to run on.
/// - `agent`: re-sent verbatim on each attempt.
/// - `backoff`: advanced on each failure and **reset on success**, so a link
///   that works is not penalised for having failed an hour ago.
///
/// # Errors
///
/// The first non-transient [`ClientError`] — a coordination answer or a protocol
/// disagreement, neither of which re-running would change.
pub async fn attempt<L>(
    link: &L,
    agent: Agent,
    backoff: &mut Backoff,
) -> Result<AgentResolving, ClientError>
where
    L: Link,
{
    loop {
        match link.run(agent.clone()).await {
            Ok(resolving) => {
                backoff.reset();
                return Ok(resolving);
            }
            Err(error) if is_transient(&error) => {
                let delay = backoff.next_delay();
                eprintln!("{agent}: {error} — retrying in {delay:?}");
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    }
}

/// As [`attempt`], but giving up once `deadline` has passed.
///
/// For work whose value expires: an aggregate that could not be delivered before
/// its successor is computed is worthless, and queueing it is how a client with a
/// constant-memory claim acquires an unbounded queue.
///
/// # Errors
///
/// As [`attempt`], plus [`ClientError::Transport`] describing the last failure if
/// the deadline passed while the link was still down.
pub async fn attempt_until<L>(
    link: &L,
    agent: Agent,
    backoff: &mut Backoff,
    deadline: Instant,
) -> Result<AgentResolving, ClientError>
where
    L: Link,
{
    loop {
        match link.run(agent.clone()).await {
            Ok(resolving) => {
                backoff.reset();
                return Ok(resolving);
            }
            Err(error) if is_transient(&error) => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(ClientError::Transport(format!(
                        "{agent}: gave up at the deadline; last failure: {error}"
                    )));
                }
                // Never sleep past the deadline — that would spend the whole
                // budget waiting rather than trying.
                let delay = backoff.next_delay().min(deadline - now);
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    use cbach_core::model::coordination_error::CoordinationError;
    use cbach_rs::builder::tell;

    use crate::link::MockLink;

    // A link answering from a script, then failing transiently for ever.
    fn scripted(replies: Vec<Result<AgentResolving, ClientError>>) -> MockLink {
        let queue = Mutex::new(replies.into_iter());
        let mut link = MockLink::new();
        link.expect_run().returning(move |_agent| {
            let reply = queue
                .lock()
                .unwrap()
                .next()
                .unwrap_or_else(|| Err(ClientError::Transport("still down".into())));
            Box::pin(async move { reply })
        });
        link
    }

    // A schedule that costs no wall-clock time.
    fn instant() -> Backoff {
        Backoff::new(Duration::ZERO, Duration::ZERO)
    }

    #[tokio::test]
    async fn attempt_should_return_the_first_success() {
        let link = scripted(vec![Ok(AgentResolving::empty())]);
        let result = attempt(&link, tell("t"), &mut instant()).await;
        assert_eq!(result.unwrap(), AgentResolving::empty());
    }

    #[tokio::test]
    async fn attempt_should_retry_a_transient_failure() {
        let link = scripted(vec![
            Err(ClientError::Connect("refused".into())),
            Err(ClientError::Transport("reset".into())),
            Ok(AgentResolving::empty()),
        ]);
        assert!(attempt(&link, tell("t"), &mut instant()).await.is_ok());
    }

    #[tokio::test]
    async fn attempt_should_not_retry_a_coordination_failure() {
        let link = scripted(vec![Err(ClientError::Coordination(
            CoordinationError::Timeout("ask(x)".into()),
        ))]);
        let result = attempt(&link, tell("t"), &mut instant()).await;
        assert!(matches!(result, Err(ClientError::Coordination(_))));
    }

    #[tokio::test]
    async fn attempt_should_not_retry_a_protocol_failure() {
        let link = scripted(vec![Err(ClientError::Protocol("bad tag".into()))]);
        assert!(matches!(
            attempt(&link, tell("t"), &mut instant()).await,
            Err(ClientError::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn attempt_should_reset_the_backoff_after_a_success() {
        let link = scripted(vec![
            Err(ClientError::Connect("refused".into())),
            Ok(AgentResolving::empty()),
        ]);
        let mut backoff = Backoff::new(Duration::from_millis(100), Duration::from_secs(10));

        assert!(attempt(&link, tell("t"), &mut backoff).await.is_ok());

        // Reset, so the next delay starts from the base rather than doubled.
        assert!(backoff.next_delay() <= Duration::from_millis(100));
    }

    #[tokio::test]
    async fn attempt_until_should_succeed_before_the_deadline() {
        let link = scripted(vec![
            Err(ClientError::Connect("refused".into())),
            Ok(AgentResolving::empty()),
        ]);
        let deadline = Instant::now() + Duration::from_secs(5);

        let result = attempt_until(&link, tell("t"), &mut instant(), deadline).await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn attempt_until_should_give_up_at_the_deadline() {
        // The script is exhausted at once, so the link stays transiently down.
        let link = scripted(vec![]);
        let deadline = Instant::now() + Duration::from_millis(50);

        let result = attempt_until(&link, tell("t"), &mut instant(), deadline).await;

        assert!(matches!(result, Err(ClientError::Transport(_))));
    }

    #[tokio::test]
    async fn attempt_until_should_not_retry_a_coordination_failure() {
        let link = scripted(vec![Err(ClientError::Coordination(
            CoordinationError::OpenTerm("t".into()),
        ))]);
        let deadline = Instant::now() + Duration::from_secs(5);

        assert!(matches!(
            attempt_until(&link, tell("t"), &mut instant(), deadline).await,
            Err(ClientError::Coordination(_))
        ));
    }
}
