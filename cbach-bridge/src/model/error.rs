//! # Bridge error
//!
//! Failures the bridge itself raises. Client-side failures keep their
//! `cbach_rs::ClientError` form until they leave the bridge, because the
//! distinction between a *transient* link failure (retry) and a *semantic*
//! coordination failure (abandon) is what drives the forwarder's control flow.

use std::fmt;

/// A failure raised by the bridge.
#[derive(Debug, PartialEq, Eq)]
pub enum BridgeError {
    /// The environment did not describe a runnable bridge.
    Configuration(String),
    /// A forwarder stopped for a reason it cannot recover from.
    Forwarder(String),
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BridgeError::Configuration(message) => {
                write!(f, "configuration error: {message}")
            }
            BridgeError::Forwarder(message) => write!(f, "forwarder error: {message}"),
        }
    }
}

impl std::error::Error for BridgeError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_should_render_each_variant() {
        assert_eq!(
            BridgeError::Configuration("no parent".into()).to_string(),
            "configuration error: no parent"
        );
        assert_eq!(
            BridgeError::Forwarder("gone".into()).to_string(),
            "forwarder error: gone"
        );
    }
}
