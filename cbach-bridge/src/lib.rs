//! # cbach-bridge
//!
//! Inter-service distributivity for cBach, built **over** the coordination model
//! rather than inside it. The bridge is an ordinary cBach *client* of two
//! services — a local one and its parent — and it carries selected terms from the
//! local **outbox** blackboard up to the parent. Neither service knows it exists;
//! distribution is enabled by running this process, not by configuring a flag.
//!
//! ## What it does
//!
//! For each configured signature `f/n`, one forwarder repeats four steps:
//!
//! 1. `ask(f(?a₀,…,?aₙ₋₁))@outbox` on the local service — this **suspends
//!    server-side**, so an idle bridge sends no traffic at all;
//! 2. rebuild the ground term from the bindings the `ask` returned;
//! 3. `tell(f(v₀,…,vₙ₋₁))@target` on the parent service;
//! 4. `get(f(v₀,…,vₙ₋₁))@outbox` on the local service, consuming what was
//!    forwarded.
//!
//! Reading before consuming is what makes delivery **at-least-once**: a crash
//! between steps 3 and 4 re-forwards the term on restart, which is preferable to
//! consuming first and losing it if the push never lands. Duplicates are therefore
//! possible and forwarded terms should carry a window or sequence field.
//!
//! ## Example
//!
//! ```no_run
//! use cbach_bridge::{bridge::Bridge, config::BridgeConfig};
//!
//! # async fn run() -> Result<(), cbach_bridge::model::error::BridgeError> {
//! let config = BridgeConfig::from_env()?;
//! Bridge::new(config).run().await
//! # }
//! ```

pub mod bridge;
pub mod config;
pub mod forwarder;
pub mod model;
