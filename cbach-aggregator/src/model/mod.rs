//! # Aggregator model
//!
//! The vocabulary of the directive protocol: the [`Operation`](operation::Operation)
//! a window is reduced by, the [`Directive`](directive::Directive) that describes
//! a job, and the aggregator's own error type.

pub mod directive;
pub mod error;
pub mod operation;
