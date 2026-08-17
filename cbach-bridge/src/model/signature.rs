//! # Signature
//!
//! A `(functor, arity)` pair: the unit in which the bridge selects what to
//! forward. Terms in cBach are flat — a functor and a list of atom fields — so a
//! signature is *all* the shape information a forwarder needs to build a template
//! and to rebuild the ground term from the bindings that template produced.
//!
//! ## Example
//!
//! ```rust
//! use cbach_bridge::model::signature::Signature;
//!
//! let signature: Signature = "mean/3".parse().unwrap();
//! assert_eq!(signature.functor(), "mean");
//! assert_eq!(signature.arity(), 3);
//! assert_eq!(signature.template().to_string(), "mean(?a0,?a1,?a2)");
//! ```

use std::fmt;
use std::str::FromStr;

use cbach_core::model::{
    agent_resolving::AgentResolving,
    term::{Leaf, Term},
};

/// The prefix of the variable names a template uses (`?a0`, `?a1`, …).
///
/// A forwarder sends one primitive per request, so these names cannot collide
/// with anything else in flight.
const VAR_PREFIX: &str = "a";

/// A `(functor, arity)` pair naming a family of terms to forward.
///
/// ## Example
///
/// ```rust
/// use cbach_bridge::model::signature::Signature;
///
/// // An arity-0 signature is the bare-atom case.
/// let alarm = Signature::new("alarm", 0);
/// assert_eq!(alarm.template().to_string(), "alarm");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    functor: Box<str>,
    arity: usize,
}

impl Signature {
    /// A signature for `functor` at `arity`.
    pub fn new(functor: impl Into<Box<str>>, arity: usize) -> Self {
        Self { functor: functor.into(), arity }
    }

    /// The functor name.
    pub fn functor(&self) -> &str {
        &self.functor
    }

    /// The number of fields.
    pub fn arity(&self) -> usize {
        self.arity
    }

    /// The all-variable template matching every term of this signature.
    ///
    /// # Returns
    ///
    /// `f(?a0,…,?a{n-1})`, or the bare atom `f` at arity 0.
    pub fn template(&self) -> Term {
        let args = (0..self.arity)
            .map(|i| Leaf::var(format!("{VAR_PREFIX}{i}")))
            .collect();
        Term::new(self.functor.clone(), args)
    }

    /// Rebuild the ground term that [`template`](Signature::template) matched.
    ///
    /// # Arguments
    ///
    /// - `resolving`: the bindings returned by the `ask` that used the template.
    ///
    /// # Returns
    ///
    /// `Some(term)` with every field bound, or `None` if a field is missing —
    /// which would mean the service answered a template it did not fill in.
    pub fn ground(&self, resolving: &AgentResolving) -> Option<Term> {
        let mut args = Vec::with_capacity(self.arity);
        for i in 0..self.arity {
            let value = resolving.get(&format!("{VAR_PREFIX}{i}"))?;
            args.push(Leaf::atom(value));
        }
        Some(Term::new(self.functor.clone(), args))
    }
}

impl fmt::Display for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.functor, self.arity)
    }
}

impl FromStr for Signature {
    type Err = String;

    /// Parse the `functor/arity` form used in configuration.
    ///
    /// # Errors
    ///
    /// A message describing why the text is not a signature: a missing `/`, an
    /// empty functor, or an unparsable arity.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (functor, arity) = text
            .split_once('/')
            .ok_or_else(|| format!("'{text}' is not a signature: expected functor/arity"))?;
        let functor = functor.trim();
        if functor.is_empty() {
            return Err(format!("'{text}' has an empty functor"));
        }
        let arity = arity
            .trim()
            .parse::<usize>()
            .map_err(|e| format!("'{text}' has an invalid arity: {e}"))?;
        Ok(Signature::new(functor, arity))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::matching::Bindings;

    fn resolving(pairs: &[(&str, &str)]) -> AgentResolving {
        let mut bindings = Bindings::new();
        for (var, value) in pairs {
            bindings.insert((*var).into(), (*value).into());
        }
        AgentResolving::new(bindings)
    }

    #[test]
    fn new_should_expose_the_functor_and_arity() {
        let signature = Signature::new("mean", 3);
        assert_eq!(signature.functor(), "mean");
        assert_eq!(signature.arity(), 3);
    }

    #[test]
    fn template_should_build_one_variable_per_field() {
        let template = Signature::new("mean", 3).template();
        assert_eq!(template.to_string(), "mean(?a0,?a1,?a2)");
        assert!(!template.is_closed());
    }

    #[test]
    fn template_should_be_a_bare_atom_at_arity_zero() {
        let template = Signature::new("alarm", 0).template();
        assert_eq!(template, Term::atom("alarm"));
        assert!(template.is_closed());
    }

    #[test]
    fn ground_should_rebuild_the_matched_term() {
        let signature = Signature::new("mean", 2);
        let term = signature
            .ground(&resolving(&[("a0", "bed7"), ("a1", "72")]))
            .unwrap();

        assert_eq!(term.to_string(), "mean(bed7,72)");
        assert!(term.is_closed());
    }

    #[test]
    fn ground_should_return_the_atom_at_arity_zero() {
        let term = Signature::new("alarm", 0).ground(&AgentResolving::empty()).unwrap();
        assert_eq!(term, Term::atom("alarm"));
    }

    #[test]
    fn ground_should_not_build_a_term_from_incomplete_bindings() {
        let signature = Signature::new("mean", 2);
        assert_eq!(signature.ground(&resolving(&[("a0", "bed7")])), None);
    }

    #[test]
    fn from_str_should_parse_the_functor_and_arity() {
        assert_eq!("mean/3".parse::<Signature>(), Ok(Signature::new("mean", 3)));
        assert_eq!("alarm/0".parse::<Signature>(), Ok(Signature::new("alarm", 0)));
    }

    #[test]
    fn from_str_should_trim_surrounding_whitespace() {
        assert_eq!(" mean / 3 ".parse::<Signature>(), Ok(Signature::new("mean", 3)));
    }

    #[test]
    fn from_str_should_reject_a_missing_separator() {
        assert!("mean".parse::<Signature>().is_err());
    }

    #[test]
    fn from_str_should_reject_an_empty_functor() {
        assert!("/3".parse::<Signature>().is_err());
    }

    #[test]
    fn from_str_should_reject_an_invalid_arity() {
        assert!("mean/x".parse::<Signature>().is_err());
        assert!("mean/-1".parse::<Signature>().is_err());
    }

    #[test]
    fn display_should_render_the_configuration_form() {
        assert_eq!(Signature::new("mean", 3).to_string(), "mean/3");
    }
}
