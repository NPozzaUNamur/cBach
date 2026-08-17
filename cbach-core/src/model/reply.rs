use std::fmt;

use super::{agent_resolving::AgentResolving, coordination_error::CoordinationError};

#[derive(Debug, PartialEq)]
pub enum Reply {
    Resolved(AgentResolving),
    Failed(CoordinationError),
    Malformed(Box<str>),
}

impl Reply {
    /// Whether the reply carries a successful resolving.
    pub fn is_resolved(&self) -> bool {
        matches!(self, Reply::Resolved(_))
    }
}

impl fmt::Display for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reply::Resolved(resolving) => write!(f, "{}", resolving),
            Reply::Failed(error) => write!(f, "failed: {}", error),
            Reply::Malformed(message) => write!(f, "malformed request: {}", message),
        }
    }
}

// ===============
// |    TESTS    |
// ===============

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_resolved_should_hold_only_for_a_resolving() {
        assert!(Reply::Resolved(AgentResolving::empty()).is_resolved());
        assert!(!Reply::Failed(CoordinationError::ActionFailed("q".into())).is_resolved());
        assert!(!Reply::Malformed("bad tag".into()).is_resolved());
    }

    #[test]
    fn display_should_render_each_variant() {
        assert_eq!(Reply::Resolved(AgentResolving::empty()).to_string(), "{}");
        assert_eq!(
            Reply::Failed(CoordinationError::Timeout("ask(x)".into())).to_string(),
            "failed: timeout: ask(x)"
        );
        assert_eq!(
            Reply::Malformed("bad tag".into()).to_string(),
            "malformed request: bad tag"
        );
    }
}
