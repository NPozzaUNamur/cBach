use std::fmt;

use cbach_core::model::coordination_error::CoordinationError;

/// Errors surfaced by the service layer (listener + connections).
#[derive(Debug, PartialEq)]
pub enum ServiceError {
    /// The socket listener failed to bind to its address.
    BindError(String),
    /// The listener failed to accept an incoming connection.
    AcceptError(String),
    /// A connection's stream read/write failed.
    ConnectionError(String),
    /// An incoming message could not be decoded into an action.
    InvalidMessage(String),
    /// The coordination engine failed to process an action.
    CoordinationFailed(CoordinationError),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServiceError::BindError(message) => write!(f, "failed to bind socket: {}", message),
            ServiceError::AcceptError(message) => write!(f, "failed to accept connection: {}", message),
            ServiceError::ConnectionError(message) => write!(f, "connection error: {}", message),
            ServiceError::InvalidMessage(message) => write!(f, "invalid message: {}", message),
            ServiceError::CoordinationFailed(error) => write!(f, "coordination failed: {}", error),
        }
    }
}

impl std::error::Error for ServiceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ServiceError::CoordinationFailed(error) => Some(error),
            _ => None,
        }
    }
}

/// Cast a [`CoordinationError`] coming from the engine into a [`ServiceError`],
/// enabling `?` propagation in the connection handler.
impl From<CoordinationError> for ServiceError {
    fn from(error: CoordinationError) -> Self {
        ServiceError::CoordinationFailed(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;

    #[test]
    fn display_should_render_string_variants() {
        assert_eq!(ServiceError::BindError("addr".into()).to_string(), "failed to bind socket: addr");
        assert_eq!(ServiceError::AcceptError("nope".into()).to_string(), "failed to accept connection: nope");
        assert_eq!(ServiceError::ConnectionError("io".into()).to_string(), "connection error: io");
        assert_eq!(ServiceError::InvalidMessage("bytes".into()).to_string(), "invalid message: bytes");
    }

    #[test]
    fn display_should_delegate_to_the_wrapped_coordination_error() {
        let error = ServiceError::CoordinationFailed(CoordinationError::ActionFailed("queue".into()));
        assert_eq!(error.to_string(), "coordination failed: action failed: queue");
    }

    #[test]
    fn from_should_wrap_a_coordination_error() {
        let error: ServiceError = CoordinationError::UnspecifiedError("boom".into()).into();
        assert_eq!(
            error,
            ServiceError::CoordinationFailed(CoordinationError::UnspecifiedError("boom".into()))
        );
    }

    #[test]
    fn source_should_expose_the_wrapped_coordination_error() {
        let error = ServiceError::CoordinationFailed(CoordinationError::ActionFailed("queue".into()));
        assert!(error.source().is_some(), "CoordinationFailed should expose its source");

        assert!(ServiceError::BindError("addr".into()).source().is_none(), "string variants have no source");
    }
}
