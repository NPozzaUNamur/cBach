use std::fmt;

#[derive(Debug, PartialEq)]
pub enum CoordinationError {
    // Raise on error while performing action
    ActionFailed(String),
    InvalidMedia(String),
    // Raises on wrong term
    OpenTerm(String),
    Conflict(String),
    UnboundLocation(String),
    Timeout(String),
    UnboundTime(String),
    UnspecifiedError(String)
}

impl fmt::Display for CoordinationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoordinationError::ActionFailed(message) => write!(f, "action failed: {}", message),
            CoordinationError::InvalidMedia(message) => write!(f, "invalid media: {}", message),
            CoordinationError::OpenTerm(message) => write!(f, "open term: {}", message),
            CoordinationError::Conflict(message) => write!(f, "binding conflict: {}", message),
            CoordinationError::UnboundLocation(message) => write!(f, "unbound location: {}", message),
            CoordinationError::Timeout(message) => write!(f, "timeout: {}", message),
            CoordinationError::UnboundTime(message) => write!(f, "unbound time: {}", message),
            CoordinationError::UnspecifiedError(message) => write!(f, "unspecified error: {}", message),
        }
    }
}

impl std::error::Error for CoordinationError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_should_render_each_variant_with_its_message() {
        assert_eq!(
            CoordinationError::ActionFailed("queue".into()).to_string(),
            "action failed: queue"
        );
        assert_eq!(
            CoordinationError::InvalidMedia("bad".into()).to_string(),
            "invalid media: bad"
        );
        assert_eq!(
            CoordinationError::UnspecifiedError("boom".into()).to_string(),
            "unspecified error: boom"
        );
        assert_eq!(
            CoordinationError::OpenTerm("f(?x)".into()).to_string(),
            "open term: f(?x)"
        );
        assert_eq!(
            CoordinationError::Conflict("?x".into()).to_string(),
            "binding conflict: ?x"
        );
        assert_eq!(
            CoordinationError::UnboundLocation("?bb".into()).to_string(),
            "unbound location: ?bb"
        );
        assert_eq!(
            CoordinationError::Timeout("ask(x)".into()).to_string(),
            "timeout: ask(x)"
        );
        assert_eq!(
            CoordinationError::UnboundTime("?d".into()).to_string(),
            "unbound time: ?d"
        );
    }
}
