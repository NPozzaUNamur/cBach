//! # cbach-client-kit
//!
//! The shared runtime of cBach's **long-running coordination clients**.
//!
//! `cbach-rs` gives a program one round-trip with a service. A client that must
//! stay up for days on an edge node needs two things more: a connection that
//! re-opens itself after the network drops, and a retry schedule that does not
//! stampede when a service comes back. Both live here, so that every such client
//! shares one implementation rather than growing its own.
//!
//! This crate is the reason "cBach is extended through clients" is an
//! architectural claim rather than a coincidence: `cbach-bridge` (inter-service
//! distributivity) and `cbach-aggregator` (aggregate-and-flush) are peers over
//! it, and neither required a change to the service, the protocol or the model.
//!
//! ## Example
//!
//! ```no_run
//! use cbach_client_kit::link::{Link, ReconnectingLink};
//! use cbach_rs::builder::tell;
//!
//! # async fn run() -> Result<(), cbach_rs::ClientError> {
//! let link = ReconnectingLink::new("127.0.0.1:2138".parse().unwrap());
//! link.run(tell("token")).await?;
//! # Ok(())
//! # }
//! ```
//!
//! ## Features
//!
//! - `mock` — expose `link::MockLink` to a dependent's tests.
//! - `test-support` — expose the `testing` module, whose helpers start a real service
//!   in-process on an ephemeral port.

pub mod address;
pub mod backoff;
pub mod link;
pub mod retry;

#[cfg(any(test, feature = "test-support"))]
pub mod testing;
