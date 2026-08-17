use crate::model::{
    action::Action,
    media::Media
};
use crate::time::Instant;
use cbach_core::model::coordination_error::CoordinationError;

use tokio::sync::oneshot::{Sender, Receiver, channel};

/// Task represents a unit of work applied to the blackboard: an [`Action`] paired
/// with the response channel on which the blackboard returns its result (now, or
/// later if the operation suspends).
pub struct Task {
    pub action: Action,
    /// The absolute deadline for this action's time budget, or `None` when it is
    /// untimed. Resolved by the engine from the action's duration at reduction; a
    /// lifetime for `tell`, a timeout for `ask`/`nask`/`get`.
    pub deadline: Option<Instant>,
    // Response channel, through which the result of the action is sent back.
    pub res_chanel: Sender<Result<Media, CoordinationError>>,
}

impl Task {
    /// A task with no time budget.
    pub fn new(action: Action) -> (Self, Receiver<Result<Media, CoordinationError>>) {
        let (tx, rx) = channel::<Result<Media, CoordinationError>>();
        (
            Self {
                action,
                deadline: None,
                res_chanel: tx,
            },
            rx
        )
    }

    /// A task whose time budget resolves to `deadline`.
    pub fn timed(
        action: Action,
        deadline: Option<Instant>,
    ) -> (Self, Receiver<Result<Media, CoordinationError>>) {
        let (tx, rx) = channel::<Result<Media, CoordinationError>>();
        (Self { action, deadline, res_chanel: tx }, rx)
    }
}
