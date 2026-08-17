//! Human-readable rendering of coordination results.

use cbach_core::model::agent_resolving::AgentResolving;

/// Render an [`AgentResolving`] for display: the agent's variable bindings, e.g.
/// `{c -> namur, t -> 20}` (sorted), or `{}` when nothing was bound.
pub fn format_resolving(resolving: &AgentResolving) -> String {
    resolving.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_should_render_an_empty_resolving() {
        assert_eq!(format_resolving(&AgentResolving::empty()), "{}");
    }

    #[test]
    fn format_should_render_sorted_bindings() {
        let mut resolving = AgentResolving::empty();
        resolving.bindings.insert("t".into(), "20".into());
        resolving.bindings.insert("c".into(), "namur".into());
        assert_eq!(format_resolving(&resolving), "{c -> namur, t -> 20}");
    }
}
