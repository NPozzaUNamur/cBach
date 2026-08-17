//! # Client error
//!
//! The error vocabulary of `cbach-rs`. [`ClientError`] is the rich inherent
//! error type; it also maps to and from `cbach_core`'s [`CoordinationError`]
//! so a [`Connection`](crate::connection::Connection) can implement
//! `cbach_core::Coordination`.

use std::fmt;

use cbach_core::model::coordination_error::CoordinationError;

/// A failure raised by the client.
#[derive(Debug)]
pub enum ClientError {
    /// Could not establish a connection to the service.
    Connect(String),
    /// A byte-level / IO failure on an established connection.
    Transport(String),
    /// A reply could not be decoded as an `AgentResolving`.
    Protocol(String),
    /// A coordination failure surfaced (or mapped) from the engine.
    Coordination(CoordinationError),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Connect(message) => write!(f, "connect error: {}", message),
            ClientError::Transport(message) => write!(f, "transport error: {}", message),
            ClientError::Protocol(message) => write!(f, "protocol error: {}", message),
            ClientError::Coordination(error) => write!(f, "coordination error: {}", error),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<CoordinationError> for ClientError {
    fn from(error: CoordinationError) -> Self {
        ClientError::Coordination(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_should_render_each_variant() {
        assert_eq!(ClientError::Connect("c".into()).to_string(), "connect error: c");
        assert_eq!(ClientError::Transport("t".into()).to_string(), "transport error: t");
        assert_eq!(ClientError::Protocol("p".into()).to_string(), "protocol error: p");
        assert_eq!(
            ClientError::Coordination(CoordinationError::UnspecifiedError("u".into())).to_string(),
            "coordination error: unspecified error: u"
        );
    }

    #[test]
    fn from_should_wrap_a_coordination_error() {
        let error: ClientError = CoordinationError::UnspecifiedError("boom".into()).into();
        assert!(matches!(error, ClientError::Coordination(_)));
    }
}
