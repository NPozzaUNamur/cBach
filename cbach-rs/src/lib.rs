//! # cbach-rs
//!
//! A Rust **client library** for the cBach coordination model. It lets a program
//! build an [`Agent`](cbach_core::model::agent::Agent), connect to a cBach
//! service, send the agent, and receive its
//! [`AgentResolving`](cbach_core::model::agent_resolving::AgentResolving).
//!
//! The service evaluates the agent's operators (`;`, `||`, `+`) **server-side**,
//! so the client only builds, sends, and decodes — it performs no operator
//! interpretation itself.
//!
//! ## Example
//!
//! ```no_run
//! use cbach_rs::{Client, bach};
//!
//! # async fn run() -> Result<(), cbach_rs::ClientError> {
//! let client = Client::default();
//! // tell(a) ; ask(a)
//! let resolving = client.run(bach!(tell(a) ; ask(a))).await?;
//! println!("{:?}", resolving);
//! # Ok(())
//! # }
//! ```
//!
//! ## Building agents
//!
//! Three equivalent ways, all producing a [`cbach_core::model::agent::Agent`]:
//!
//! - the [`bach!`] macro — compile-time cBach syntax;
//! - the [`builder`] free functions / [`AgentExt`] fluent trait;
//! - the [`lang`] feature — parse cBach source strings at runtime.

// Allow the re-exported `bach!` macro's `::cbach_rs::…` paths to resolve inside
// this crate's own tests.
extern crate self as cbach_rs;

pub mod builder;
pub mod client;
pub mod connection;
pub mod error;
pub mod transport;

#[cfg(feature = "blocking")]
pub mod blocking;

#[cfg(feature = "lang")]
pub mod lang;

pub use builder::AgentExt;
pub use client::{Client, ClientConfig};
pub use connection::Connection;
pub use error::ClientError;

/// Build a [`cbach_core::model::agent::Agent`] from cBach surface syntax.
///
/// See [`cbach_rs_macros::bach`].
pub use cbach_rs_macros::bach;
