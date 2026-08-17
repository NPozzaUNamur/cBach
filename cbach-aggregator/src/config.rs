//! What the aggregator must know before it can read a directive: which service
//! to talk to, and which blackboard the directives arrive on. The rest, what to
//! aggregate, how, and over which window, arrives as coordination data at
//! runtime.
//!
//! The jobs are configured through the medium, but the endpoint is a deployment
//! fact, like the parent address of the bridge. A process cannot read its
//! configuration from a blackboard it does not know how to reach yet.
//!
//! | Variable | Required | Meaning |
//! |---|---|---|
//! | `CBACH_AGG_SERVICE` | no | Service address (default `127.0.0.1:2138`) |
//! | `CBACH_AGG_CONTROL` | no | Blackboard directives arrive on (default `control`) |
//! | `CBACH_AGG_JOBS` | no | Most concurrent jobs (default `64`) |

use std::net::SocketAddr;

use cbach_client_kit::address::resolve;
use cbach_core::model::term::Leaf;

use crate::model::error::AggregatorError;

/// Address of the service the aggregator is a client of.
pub const SERVICE_ENV: &str = "CBACH_AGG_SERVICE";
/// Blackboard directives arrive on.
pub const CONTROL_ENV: &str = "CBACH_AGG_CONTROL";
/// Most concurrent jobs.
pub const JOBS_ENV: &str = "CBACH_AGG_JOBS";

/// Default service address, on the default port of `cbach-service`.
const DEFAULT_SERVICE: &str = "127.0.0.1:2138";
/// Default control blackboard.
const DEFAULT_CONTROL: &str = "control";
/// Default job capacity. Each job holds two parked connections, so this also
/// bounds the file descriptors an untrusted requester can make the process open.
const DEFAULT_JOBS: usize = 64;

/// The raw, unvalidated form: one optional string per variable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawConfig {
    /// Raw `CBACH_AGG_SERVICE`.
    pub service: Option<String>,
    /// Raw `CBACH_AGG_CONTROL`.
    pub control: Option<String>,
    /// Raw `CBACH_AGG_JOBS`.
    pub jobs: Option<String>,
}

impl RawConfig {
    /// Read every variable from the process environment.
    pub fn from_env() -> Self {
        Self {
            service: std::env::var(SERVICE_ENV).ok(),
            control: std::env::var(CONTROL_ENV).ok(),
            jobs: std::env::var(JOBS_ENV).ok(),
        }
    }
}

/// A validated aggregator configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct AggregatorConfig {
    /// The service this aggregator is a client of.
    pub service: SocketAddr,
    /// The blackboard directives arrive on.
    pub control: Leaf,
    /// The most jobs that may run at once.
    pub jobs: usize,
}

impl AggregatorConfig {
    /// Validate a [`RawConfig`].
    ///
    /// # Errors
    ///
    /// [`AggregatorError::Configuration`] when a value does not parse, or when
    /// the job capacity is zero, because it would refuse every directive.
    pub fn parse(raw: RawConfig) -> Result<Self, AggregatorError> {
        let service = raw.service.unwrap_or_else(|| DEFAULT_SERVICE.to_string());
        let service = resolve(&service)
            .map_err(|e| AggregatorError::Configuration(format!("invalid {SERVICE_ENV}: {e}")))?;

        let jobs = match raw.jobs {
            None => DEFAULT_JOBS,
            Some(raw) => match raw.trim().parse::<usize>() {
                Ok(0) | Err(_) => {
                    return Err(AggregatorError::Configuration(format!(
                        "invalid {JOBS_ENV} '{raw}': expected a positive whole number"
                    )));
                }
                Ok(jobs) => jobs,
            },
        };

        Ok(Self {
            service,
            control: Leaf::atom(raw.control.unwrap_or_else(|| DEFAULT_CONTROL.to_string())),
            jobs,
        })
    }

    /// Build a configuration from the process environment.
    ///
    /// # Errors
    ///
    /// As [`AggregatorConfig::parse`].
    pub fn from_env() -> Result<Self, AggregatorError> {
        Self::parse(RawConfig::from_env())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_should_use_the_defaults_when_nothing_is_set() {
        let config = AggregatorConfig::parse(RawConfig::default()).unwrap();

        assert_eq!(config.service, DEFAULT_SERVICE.parse().unwrap());
        assert_eq!(config.control, Leaf::atom(DEFAULT_CONTROL));
        assert_eq!(config.jobs, DEFAULT_JOBS);
    }

    #[test]
    fn parse_should_read_each_variable() {
        let config = AggregatorConfig::parse(RawConfig {
            service: Some("10.0.0.1:2138".to_string()),
            control: Some("jobs".to_string()),
            jobs: Some("8".to_string()),
        })
        .unwrap();

        assert_eq!(config.service, "10.0.0.1:2138".parse().unwrap());
        assert_eq!(config.control, Leaf::atom("jobs"));
        assert_eq!(config.jobs, 8);
    }

    #[test]
    fn parse_should_accept_a_hostname() {
        // Every container deployment addresses its peers by name.
        let raw = RawConfig { service: Some("localhost:2138".into()), ..RawConfig::default() };
        assert_eq!(AggregatorConfig::parse(raw).unwrap().service.port(), 2138);
    }

    #[test]
    fn parse_should_reject_a_malformed_address() {
        let raw = RawConfig { service: Some("not-an-addr".into()), ..RawConfig::default() };
        let error = AggregatorConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains(SERVICE_ENV));
    }

    #[test]
    fn parse_should_reject_a_non_integer_capacity() {
        let raw = RawConfig { jobs: Some("many".into()), ..RawConfig::default() };
        let error = AggregatorConfig::parse(raw).unwrap_err();
        assert!(error.to_string().contains(JOBS_ENV));
    }

    #[test]
    fn parse_should_reject_a_zero_capacity() {
        // A capacity of zero would refuse every directive, silently.
        let raw = RawConfig { jobs: Some("0".into()), ..RawConfig::default() };
        assert!(AggregatorConfig::parse(raw).is_err());
    }

    #[test]
    fn from_env_should_read_the_process_environment() {
        // This test only reads, so it is safe next to the other tests. Reading
        // must not panic, whatever the environment contains.
        let _ = RawConfig::from_env();
        let _ = AggregatorConfig::from_env();
    }
}
