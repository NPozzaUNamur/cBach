//! # Address
//!
//! Turning a configured `host:port` into a [`SocketAddr`].
//!
//! `SocketAddr`'s own `FromStr` accepts only a **numeric** address, so
//! `10.0.0.1:2138` parses and `gateway:2138` does not. Every container
//! deployment addresses its peers by name, so a client that parses its
//! configuration with `SocketAddr::from_str` alone works on a laptop and fails
//! the moment it is deployed. This resolves both.
//!
//! Resolution happens **once, at start-up**. That is right for a container
//! topology whose peers are up before the client is, and wrong for one whose
//! addresses change underneath it — a re-resolving link is future work, and
//! [`ReconnectingLink`](crate::link::ReconnectingLink) would be where it went.
//!
//! ## Example
//!
//! ```rust
//! use cbach_client_kit::address::resolve;
//!
//! assert!(resolve("127.0.0.1:2138").is_ok());
//! assert!(resolve("localhost:2138").is_ok());
//! assert!(resolve("no-port").is_err());
//! ```

use std::net::{SocketAddr, ToSocketAddrs};

/// Resolve `host:port` — a numeric address or a name — to one [`SocketAddr`].
///
/// # Arguments
///
/// - `address`: `host:port`, where `host` may be an IP literal or a hostname.
///
/// # Returns
///
/// The first address the host resolves to.
///
/// # Errors
///
/// A message describing why it could not be resolved: a malformed value, an
/// unknown host, or a host that resolved to nothing.
pub fn resolve(address: &str) -> Result<SocketAddr, String> {
    // The fast path, and the only one that cannot block.
    if let Ok(parsed) = address.parse::<SocketAddr>() {
        return Ok(parsed);
    }

    address
        .to_socket_addrs()
        .map_err(|e| format!("'{address}' could not be resolved: {e}"))?
        .next()
        .ok_or_else(|| format!("'{address}' resolved to no address"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_should_accept_a_numeric_address() {
        assert_eq!(resolve("127.0.0.1:2138").unwrap(), "127.0.0.1:2138".parse().unwrap());
    }

    #[test]
    fn resolve_should_accept_an_ipv6_address() {
        assert!(resolve("[::1]:2138").is_ok());
    }

    #[test]
    fn resolve_should_accept_a_hostname() {
        // The case every container deployment needs, and the one `SocketAddr`
        // alone rejects.
        let resolved = resolve("localhost:2138").expect("localhost always resolves");
        assert_eq!(resolved.port(), 2138);
    }

    #[test]
    fn resolve_should_reject_a_value_without_a_port() {
        assert!(resolve("gateway").is_err());
    }

    #[test]
    fn resolve_should_reject_an_unknown_host() {
        let error = resolve("no-such-host.invalid:2138").unwrap_err();
        assert!(error.contains("no-such-host.invalid"), "got {error}");
    }
}
