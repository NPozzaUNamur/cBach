//! The aggregate-and-flush client. It consumes tuples from one blackboard,
//! reduces each tumbling window to one value per group, and tells the summary
//! to another blackboard. The raw stream is consumed as it is read, so it does
//! not accumulate on the node.
//!
//! Jobs are not configured by environment variables. A requester tells a
//! directive to a control blackboard, and the aggregator answers `added(job7)`,
//! or `rejected(job7, "...")` if the directive cannot be run. The requester
//! confirms with `ask(added(job7))` and cancels by consuming the
//! acknowledgement with `get(added(job7))`. A parked `nask(added(job7))`
//! detects the cancellation, because the engine wakes it when the term is
//! taken.
//!
//! Configuration, confirmation and cancellation use only the four coordination
//! primitives. Only the endpoint is a deployment fact, see [`config`].

pub mod accumulator;
pub mod aggregator;
pub mod config;
pub mod control;
pub mod job;
pub mod model;
pub mod registry;
pub mod window;
