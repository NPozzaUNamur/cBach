//! Failures the aggregator raises for itself. The failure of a directive is not
//! one of them. It goes back to the requester as `rejected(ID, "reason")`,
//! because the requester is usually on another node and cannot read the stderr
//! of this process.

use std::fmt;

/// A failure raised by the aggregator.
#[derive(Debug, PartialEq, Eq)]
pub enum AggregatorError {
    /// The environment did not describe a runnable aggregator.
    Configuration(String),
    /// A supervised task stopped for a reason it cannot recover from.
    Task(String),
}

impl fmt::Display for AggregatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AggregatorError::Configuration(message) => {
                write!(f, "configuration error: {message}")
            }
            AggregatorError::Task(message) => write!(f, "task error: {message}"),
        }
    }
}

impl std::error::Error for AggregatorError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_should_render_each_variant() {
        assert_eq!(
            AggregatorError::Configuration("no address".into()).to_string(),
            "configuration error: no address"
        );
        assert_eq!(
            AggregatorError::Task("gone".into()).to_string(),
            "task error: gone"
        );
    }
}
