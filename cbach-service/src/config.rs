//! # Configuration
//!
//! Reads the service's runtime configuration from the environment. Currently
//! just the bind address, via the `CBACH_BIND` variable.
//!
//! ## Example
//!
//! ```rust
//! use cbach_service::config::parse_bind;
//!
//! // Unset → fall back to the listener default (loopback).
//! assert_eq!(parse_bind(None), Ok(None));
//! // Set → parsed and used as-is.
//! assert!(parse_bind(Some("0.0.0.0:2138".to_string())).unwrap().is_some());
//! ```

use std::net::SocketAddr;

/// Environment variable that overrides the bind address.
pub const BIND_ENV: &str = "CBACH_BIND";

/// Parse an optional bind address.
///
/// # Arguments
///
/// - `value`: the raw `CBACH_BIND` value, or `None` if it is unset.
///
/// # Returns
///
/// - `Ok(None)` when unset — the caller should use the listener default.
/// - `Ok(Some(addr))` when set to a valid `host:port`.
///
/// # Errors
///
/// A message describing the malformed value when set but unparsable.
pub fn parse_bind(value: Option<String>) -> Result<Option<SocketAddr>, String> {
    match value {
        None => Ok(None),
        Some(raw) => raw
            .parse::<SocketAddr>()
            .map(Some)
            .map_err(|e| format!("invalid {BIND_ENV} '{raw}': {e}")),
    }
}

/// Resolve the bind address from the process environment (`CBACH_BIND`).
///
/// # Returns
///
/// As [`parse_bind`], reading the value from the environment.
pub fn bind_from_env() -> Result<Option<SocketAddr>, String> {
    parse_bind(std::env::var(BIND_ENV).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bind_should_return_none_when_unset() {
        assert_eq!(parse_bind(None), Ok(None));
    }

    #[test]
    fn parse_bind_should_accept_a_valid_address() {
        let addr = parse_bind(Some("0.0.0.0:2138".to_string())).unwrap().unwrap();
        assert_eq!(addr, "0.0.0.0:2138".parse().unwrap());
    }

    #[test]
    fn parse_bind_should_reject_a_malformed_address() {
        let result = parse_bind(Some("not-an-addr".to_string()));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains(BIND_ENV));
    }
}
