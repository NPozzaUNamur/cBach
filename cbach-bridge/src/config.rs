//! # Configuration
//!
//! What the bridge needs to know: the two services it is a client of, the
//! blackboards it reads from and writes to, and the signatures it forwards.
//!
//! Parsing is split in two so it stays testable without touching the process
//! environment: [`BridgeConfig::parse`] works on a [`RawConfig`] of plain
//! strings, and [`BridgeConfig::from_env`] is the thin shell that fills one in
//! from the environment.
//!
//! | Variable | Required | Meaning |
//! |---|---|---|
//! | `CBACH_BRIDGE_LOCAL` | no | Address of the local service (default `127.0.0.1:2138`) |
//! | `CBACH_BRIDGE_PARENT` | **yes** | Address of the parent service |
//! | `CBACH_BRIDGE_FORWARD` | **yes** | Signatures to forward, e.g. `mean/3,alarm/1` |
//! | `CBACH_BRIDGE_OUTBOX` | no | Local blackboard to drain (default: the service's default) |
//! | `CBACH_BRIDGE_TARGET` | no | Parent blackboard to write to (default: the parent's default) |
//! | `CBACH_BRIDGE_LIFETIME` | no | Lifetime in milliseconds attached to each forwarded `tell` |
//!
//! ## Example
//!
//! ```rust
//! use cbach_bridge::config::{BridgeConfig, RawConfig};
//!
//! let raw = RawConfig {
//!     parent: Some("10.0.0.1:2138".to_string()),
//!     forward: Some("mean/3,alarm/1".to_string()),
//!     ..RawConfig::default()
//! };
//! let config = BridgeConfig::parse(raw).unwrap();
//! assert_eq!(config.signatures.len(), 2);
//! ```

use std::net::SocketAddr;

use cbach_client_kit::address::resolve;
use cbach_core::model::{term::Leaf, time::TimeSpec};

use crate::model::{error::BridgeError, signature::Signature};

/// Address of the local service the bridge drains.
pub const LOCAL_ENV: &str = "CBACH_BRIDGE_LOCAL";
/// Address of the parent service the bridge pushes to.
pub const PARENT_ENV: &str = "CBACH_BRIDGE_PARENT";
/// Comma-separated `functor/arity` signatures to forward.
pub const FORWARD_ENV: &str = "CBACH_BRIDGE_FORWARD";
/// Local blackboard identifier to drain.
pub const OUTBOX_ENV: &str = "CBACH_BRIDGE_OUTBOX";
/// Parent blackboard identifier to write to.
pub const TARGET_ENV: &str = "CBACH_BRIDGE_TARGET";
/// Lifetime, in milliseconds, attached to each forwarded `tell`.
pub const LIFETIME_ENV: &str = "CBACH_BRIDGE_LIFETIME";

/// Default address of the local service — the `cbach-service` default port.
const DEFAULT_LOCAL: &str = "127.0.0.1:2138";

/// The raw, unvalidated form of the configuration: one optional string per
/// variable.
///
/// ## Example
///
/// ```rust
/// use cbach_bridge::config::RawConfig;
///
/// let raw = RawConfig { parent: Some("127.0.0.1:3000".into()), ..RawConfig::default() };
/// assert!(raw.local.is_none());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawConfig {
    /// Raw `CBACH_BRIDGE_LOCAL`.
    pub local: Option<String>,
    /// Raw `CBACH_BRIDGE_PARENT`.
    pub parent: Option<String>,
    /// Raw `CBACH_BRIDGE_FORWARD`.
    pub forward: Option<String>,
    /// Raw `CBACH_BRIDGE_OUTBOX`.
    pub outbox: Option<String>,
    /// Raw `CBACH_BRIDGE_TARGET`.
    pub target: Option<String>,
    /// Raw `CBACH_BRIDGE_LIFETIME`.
    pub lifetime: Option<String>,
}

impl RawConfig {
    /// Read every variable from the process environment, unset ones staying `None`.
    pub fn from_env() -> Self {
        Self {
            local: std::env::var(LOCAL_ENV).ok(),
            parent: std::env::var(PARENT_ENV).ok(),
            forward: std::env::var(FORWARD_ENV).ok(),
            outbox: std::env::var(OUTBOX_ENV).ok(),
            target: std::env::var(TARGET_ENV).ok(),
            lifetime: std::env::var(LIFETIME_ENV).ok(),
        }
    }
}

/// A validated bridge configuration.
///
/// ## Example
///
/// ```rust
/// use cbach_bridge::config::{BridgeConfig, RawConfig};
///
/// let raw = RawConfig {
///     parent: Some("127.0.0.1:3000".to_string()),
///     forward: Some("alarm/1".to_string()),
///     outbox: Some("outbox".to_string()),
///     ..RawConfig::default()
/// };
/// let config = BridgeConfig::parse(raw).unwrap();
/// assert_eq!(config.outbox.unwrap().to_string(), "outbox");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeConfig {
    /// The local service, whose outbox the bridge drains.
    pub local: SocketAddr,
    /// The parent service, to which forwarded terms are told.
    pub parent: SocketAddr,
    /// The local blackboard to drain, or `None` for the service's default.
    pub outbox: Option<Leaf>,
    /// The parent blackboard to write to, or `None` for the parent's default.
    pub target: Option<Leaf>,
    /// The signatures to forward; never empty.
    pub signatures: Vec<Signature>,
    /// A lifetime attached to each forwarded `tell`, or `None` for an untimed one.
    pub lifetime: Option<TimeSpec>,
}

impl BridgeConfig {
    /// Validate a [`RawConfig`] into a runnable configuration.
    ///
    /// # Errors
    ///
    /// [`BridgeError::Configuration`] when a required variable is missing, an
    /// address or lifetime does not parse, or the signature list is empty or
    /// malformed.
    pub fn parse(raw: RawConfig) -> Result<Self, BridgeError> {
        let local = parse_addr(LOCAL_ENV, raw.local.unwrap_or_else(|| DEFAULT_LOCAL.to_string()))?;
        let parent = parse_addr(PARENT_ENV, require(PARENT_ENV, raw.parent)?)?;
        let signatures = parse_signatures(require(FORWARD_ENV, raw.forward)?)?;
        let lifetime = raw.lifetime.map(parse_lifetime).transpose()?;

        Ok(Self {
            local,
            parent,
            outbox: raw.outbox.map(Leaf::atom),
            target: raw.target.map(Leaf::atom),
            signatures,
            lifetime,
        })
    }

    /// Build a configuration from the process environment.
    ///
    /// # Errors
    ///
    /// As [`BridgeConfig::parse`].
    pub fn from_env() -> Result<Self, BridgeError> {
        Self::parse(RawConfig::from_env())
    }
}

// A variable that has no default: absent is a configuration error.
fn require(name: &str, value: Option<String>) -> Result<String, BridgeError> {
    value.ok_or_else(|| BridgeError::Configuration(format!("{name} is not set")))
}

// A socket address, reported against the variable it came from.
//
// Resolves a hostname as well as a numeric address: a compose deployment
// addresses its peers by name, and `SocketAddr::from_str` alone would refuse it.
fn parse_addr(name: &str, raw: String) -> Result<SocketAddr, BridgeError> {
    resolve(&raw).map_err(|e| BridgeError::Configuration(format!("invalid {name}: {e}")))
}

// A non-empty, comma-separated list of `functor/arity` signatures.
fn parse_signatures(raw: String) -> Result<Vec<Signature>, BridgeError> {
    let signatures = raw
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::parse::<Signature>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| BridgeError::Configuration(format!("invalid {FORWARD_ENV}: {e}")))?;

    if signatures.is_empty() {
        return Err(BridgeError::Configuration(format!(
            "{FORWARD_ENV} lists no signature: the bridge would forward nothing"
        )));
    }
    Ok(signatures)
}

// A lifetime in whole milliseconds.
fn parse_lifetime(raw: String) -> Result<TimeSpec, BridgeError> {
    raw.trim()
        .parse::<u64>()
        .map(TimeSpec::millis)
        .map_err(|e| BridgeError::Configuration(format!("invalid {LIFETIME_ENV} '{raw}': {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A raw config carrying only the two required variables.
    fn minimal() -> RawConfig {
        RawConfig {
            parent: Some("127.0.0.1:3000".to_string()),
            forward: Some("mean/3".to_string()),
            ..RawConfig::default()
        }
    }

    #[test]
    fn parse_should_accept_the_minimal_configuration() {
        let config = BridgeConfig::parse(minimal()).unwrap();

        assert_eq!(config.parent, "127.0.0.1:3000".parse().unwrap());
        assert_eq!(config.signatures, vec![Signature::new("mean", 3)]);
    }

    #[test]
    fn parse_should_default_the_local_address() {
        let config = BridgeConfig::parse(minimal()).unwrap();
        assert_eq!(config.local, DEFAULT_LOCAL.parse().unwrap());
    }

    #[test]
    fn parse_should_default_both_blackboards_to_none() {
        let config = BridgeConfig::parse(minimal()).unwrap();
        assert_eq!(config.outbox, None);
        assert_eq!(config.target, None);
        assert_eq!(config.lifetime, None);
    }

    #[test]
    fn parse_should_read_the_optional_variables() {
        let raw = RawConfig {
            local: Some("127.0.0.1:4000".to_string()),
            outbox: Some("outbox".to_string()),
            target: Some("ward".to_string()),
            lifetime: Some("600000".to_string()),
            ..minimal()
        };
        let config = BridgeConfig::parse(raw).unwrap();

        assert_eq!(config.local, "127.0.0.1:4000".parse().unwrap());
        assert_eq!(config.outbox, Some(Leaf::atom("outbox")));
        assert_eq!(config.target, Some(Leaf::atom("ward")));
        assert_eq!(config.lifetime, Some(TimeSpec::millis(600_000)));
    }

    #[test]
    fn parse_should_accept_several_signatures() {
        let raw = RawConfig { forward: Some("mean/3, alarm/1 ,beat/0".to_string()), ..minimal() };
        let config = BridgeConfig::parse(raw).unwrap();

        assert_eq!(
            config.signatures,
            vec![
                Signature::new("mean", 3),
                Signature::new("alarm", 1),
                Signature::new("beat", 0),
            ]
        );
    }

    #[test]
    fn parse_should_reject_a_missing_parent() {
        let raw = RawConfig { parent: None, ..minimal() };
        let error = BridgeConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains(PARENT_ENV));
    }

    #[test]
    fn parse_should_reject_a_missing_forward_list() {
        let raw = RawConfig { forward: None, ..minimal() };
        let error = BridgeConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains(FORWARD_ENV));
    }

    #[test]
    fn parse_should_reject_an_empty_forward_list() {
        let raw = RawConfig { forward: Some(" , ".to_string()), ..minimal() };
        let error = BridgeConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains("forward nothing"));
    }

    #[test]
    fn parse_should_reject_a_malformed_signature() {
        let raw = RawConfig { forward: Some("mean/3,broken".to_string()), ..minimal() };
        assert!(BridgeConfig::parse(raw).is_err());
    }

    #[test]
    fn parse_should_accept_a_hostname() {
        // What a compose deployment actually passes.
        let raw = RawConfig { parent: Some("localhost:2138".to_string()), ..minimal() };
        assert_eq!(BridgeConfig::parse(raw).unwrap().parent.port(), 2138);
    }

    #[test]
    fn parse_should_reject_a_malformed_address() {
        let raw = RawConfig { parent: Some("not-an-addr".to_string()), ..minimal() };
        let error = BridgeConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains(PARENT_ENV));

        let raw = RawConfig { local: Some("nope".to_string()), ..minimal() };
        let error = BridgeConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains(LOCAL_ENV));
    }

    #[test]
    fn parse_should_reject_a_malformed_lifetime() {
        let raw = RawConfig { lifetime: Some("ten minutes".to_string()), ..minimal() };
        let error = BridgeConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains(LIFETIME_ENV));
    }

    #[test]
    fn parse_should_reject_a_configuration_with_no_required_variable() {
        let raw = RawConfig { parent: None, forward: None, ..RawConfig::default() };
        assert!(BridgeConfig::parse(raw).is_err());
    }

    #[test]
    fn from_env_should_read_the_process_environment() {
        // Read-only, so it is safe to run alongside every other test: whatever
        // the environment holds, reading it must not panic, and an unconfigured
        // environment must surface as an error rather than a default bridge.
        let raw = RawConfig::from_env();
        match raw.parent {
            None => assert!(BridgeConfig::from_env().is_err()),
            Some(_) => {
                let _ = BridgeConfig::from_env();
            }
        }
    }
}
