//! Service address: parsing an `ip` + `port` and prompting the user for them.

use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};

use crate::input::{LineReader, ReadOutcome};

/// Parse a host and port into a [`SocketAddr`].
///
/// The host may be a numeric IP or a hostname (e.g. a Docker Compose service
/// name); a hostname is resolved via the system resolver.
///
/// # Errors
///
/// A message describing a malformed port or an unresolvable host.
pub fn parse_addr(host: &str, port: &str) -> Result<SocketAddr, String> {
    let host = host.trim();
    let port: u16 = port
        .trim()
        .parse()
        .map_err(|_| format!("invalid port '{}'", port.trim()))?;

    // A numeric IP needs no lookup; a hostname is resolved.
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve '{host}': {e}"))?
        .next()
        .ok_or_else(|| format!("'{host}' resolved to no address"))
}

/// Prompt for the service IP and port until a valid address is entered.
///
/// # Returns
///
/// - `Ok(Some(addr))` once a valid address is read;
/// - `Ok(None)` if input ends (Ctrl-C / Ctrl-D / EOF) before that.
pub fn prompt_addr(
    reader: &mut dyn LineReader,
    output: &mut impl Write,
) -> io::Result<Option<SocketAddr>> {
    loop {
        let ReadOutcome::Line(host) = reader.read_line("Service IP: ") else {
            return Ok(None);
        };
        let ReadOutcome::Line(port) = reader.read_line("Service port: ") else {
            return Ok(None);
        };

        match parse_addr(&host, &port) {
            Ok(addr) => return Ok(Some(addr)),
            Err(message) => writeln!(output, "{message} — please try again.")?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::ScriptedReader;

    #[test]
    fn parse_addr_should_accept_a_valid_ip_and_port() {
        assert_eq!(
            parse_addr("127.0.0.1", "2138").unwrap(),
            "127.0.0.1:2138".parse().unwrap()
        );
    }

    #[test]
    fn parse_addr_should_resolve_a_hostname() {
        // localhost resolves locally (via /etc/hosts) — no network needed.
        assert!(parse_addr("localhost", "2138").is_ok());
    }

    #[test]
    fn parse_addr_should_reject_an_empty_host() {
        assert!(parse_addr("", "2138").is_err());
    }

    #[test]
    fn parse_addr_should_reject_a_bad_port() {
        assert!(parse_addr("127.0.0.1", "99999").is_err());
    }

    #[test]
    fn prompt_addr_should_return_the_parsed_address() {
        let mut reader = ScriptedReader::lines(&["127.0.0.1", "2138"]);
        let mut output = Vec::new();
        let addr = prompt_addr(&mut reader, &mut output).unwrap();
        assert_eq!(addr, Some("127.0.0.1:2138".parse().unwrap()));
    }

    #[test]
    fn prompt_addr_should_reprompt_on_invalid_input() {
        // A bad port re-prompts deterministically (no name resolution involved).
        let mut reader = ScriptedReader::lines(&["127.0.0.1", "99999", "127.0.0.1", "2138"]);
        let mut output = Vec::new();
        let addr = prompt_addr(&mut reader, &mut output).unwrap();
        assert_eq!(addr, Some("127.0.0.1:2138".parse().unwrap()));
        assert!(String::from_utf8(output).unwrap().contains("please try again"));
    }

    #[test]
    fn prompt_addr_should_return_none_on_end_of_input() {
        let mut reader = ScriptedReader::lines(&[]);
        let mut output = Vec::new();
        assert_eq!(prompt_addr(&mut reader, &mut output).unwrap(), None);
    }
}
