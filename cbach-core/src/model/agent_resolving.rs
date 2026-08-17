use std::fmt;

use super::matching::Bindings;

#[derive(Debug, PartialEq, Clone, Default)]
pub struct AgentResolving {
    pub bindings: Bindings,
}

impl AgentResolving {

    pub fn new(bindings: Bindings) -> Self {
        Self { bindings }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn get(&self, var: &str) -> Option<&str> {
        self.bindings.get(var).map(AsRef::as_ref)
    }
}

impl fmt::Display for AgentResolving {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {

        let mut entries: Vec<_> = self.bindings.iter().collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        write!(f, "{{")?;
        for (i, (var, value)) in entries.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{var} -> {value}")?;
        }
        write!(f, "}}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_should_return_a_bound_value() {
        let mut res = AgentResolving::empty();
        res.bindings.insert("c".into(), "namur".into());
        assert_eq!(res.get("c"), Some("namur"));
        assert_eq!(res.get("absent"), None);
    }

    #[test]
    fn display_should_render_sorted_bindings() {
        let mut res = AgentResolving::empty();
        res.bindings.insert("t".into(), "20".into());
        res.bindings.insert("c".into(), "namur".into());
        assert_eq!(res.to_string(), "{c -> namur, t -> 20}");
    }

    #[test]
    fn display_should_render_an_empty_resolving() {
        assert_eq!(AgentResolving::empty().to_string(), "{}");
    }
}
