//! # Language bridge
//!
//! Runs cBach **source strings**. Because `cbach-language` already parses into a
//! `cbach_core::Agent`, this is a thin wrapper: [`parse`] maps the parser's error
//! into a [`ClientError`], and [`Client::run_str`](crate::Client::run_str) parses
//! then sends. Gated behind the `lang` feature.

use cbach_core::model::{agent::Agent, agent_resolving::AgentResolving, term::Term};

use crate::client::Client;
use crate::error::ClientError;

/// Parse cBach source into an [`Agent`].
///
/// # Errors
///
/// [`ClientError::Protocol`] if `src` is not valid cBach syntax.
pub fn parse(src: &str) -> Result<Agent, ClientError> {
    cbach_language::parser::parse(src)
        .map_err(|e| ClientError::Protocol(format!("parse error: {:?}", e)))
}

/// Parse a single [`Term`] — a tuple or a bare atom, not a whole agent.
///
/// A client that receives a **pattern as data** — a template carried inside a
/// tuple — needs this. Using it rather than a hand-rolled parser is what keeps
/// one grammar between the client and the service.
///
/// The text is whitespace-sensitive and variables are `?name`: `hr(?p,?v)`
/// parses, `hr(?p, ?v)` does not, and `_` is an ordinary atom rather than a
/// wildcard.
///
/// # Errors
///
/// [`ClientError::Protocol`] if `src` is not exactly one complete term.
pub fn parse_term(src: &str) -> Result<Term, ClientError> {
    cbach_language::parser::parse_term(src)
        .map_err(|e| ClientError::Protocol(format!("parse error: {:?}", e)))
}

impl Client {
    /// Parse `src` into an agent and run it against the service.
    ///
    /// # Errors
    ///
    /// [`ClientError::Protocol`] on a parse error, otherwise as [`Client::run`].
    pub async fn run_str(&self, src: &str) -> Result<AgentResolving, ClientError> {
        self.run(parse(src)?).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::{action::Action, agent::Agent};

    #[test]
    fn parse_should_produce_an_agent() {
        assert_eq!(
            parse("tell(token)").unwrap(),
            Agent::Primitive(Action::tell("token".into()))
        );
    }

    #[test]
    fn parse_should_error_on_invalid_syntax() {
        assert!(matches!(parse("tell(token)@"), Err(ClientError::Protocol(_))));
    }

    #[test]
    fn parse_term_should_produce_a_term() {
        use cbach_core::model::term::Leaf;
        assert_eq!(
            parse_term("hr(?p,?v)").unwrap(),
            cbach_core::model::term::Term::new("hr", vec![Leaf::var("p"), Leaf::var("v")])
        );
    }

    #[test]
    fn parse_term_should_error_on_a_nested_term() {
        assert!(matches!(parse_term("f(g(a))"), Err(ClientError::Protocol(_))));
    }
}
