//! # Task Handler
//!
//! The dispatch contract of the coordination layer: *accept a [`Task`] and answer
//! it on its response channel* — now, or later if the operation suspends.
//!
//! It is deliberately one trait rather than one per component, because the
//! implementors are heterogeneous and compose:
//!
//! - [`Blackboard`](crate::blackboard::Blackboard) — the leaf: a data space that
//!   resolves the task against its store and suspension buckets;
//! - [`Space`](crate::space::Space) — the composite: routes the task to the
//!   blackboard its [`Action`](cbach_core::model::action::Action) names, creating
//!   that blackboard on first reference;
//! - a *virtual blackboard* (future work) — a proxy holding no store at all, which
//!   forwards the task to a remote node.
//!
//! Because they share this contract, a `Space` may hold any mix of them, and an
//! [`Engine`](crate::engine::Engine) is indifferent to which it talks to.

use mockall::automock;

use crate::model::task::Task;

/// A target that accepts a [`Task`] and answers it on the task's response channel.
#[automock]
pub trait TaskHandler {
    /// Handle a task, atomically with respect to the data it touches.
    ///
    /// The call never blocks: an operation that cannot be resolved immediately
    /// parks its response channel rather than its caller.
    fn handle_task(&self, task: Task);
}
