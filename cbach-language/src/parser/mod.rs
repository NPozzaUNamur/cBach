use nom::{Err, Parser, combinator::all_consuming, error::{Error, ErrorKind}};
use cbach_core::model::{agent::Agent, term::Term};

mod media;
mod term;
mod time;
mod primitive;
mod agent;


/// Parse cBach concrete syntax into a [`cbach_core::model::agent::Agent`].
///
/// ### Arguments
///
/// * `input` - The agent text to parse.
///
/// ### Returns
///
/// * `Result<Agent, Err<Error<&str>>>` - The parsed agent, or a parse error.
pub fn parse<'a>(input: &'a str) -> Result<Agent, Err<Error<&'a str>>> {
    agent::parse_agent(input)
}


/// Parse a single [`Term`] — a compound `f(l₁,…,lₙ)` or a bare atom.
///
/// The agent grammar embeds terms but never exposes one on its own. A client that
/// receives a *pattern* as data — a template carried inside a tuple, say — needs
/// exactly this, and must get it from the same grammar the service parses rather
/// than from a second one grown client-side.
///
/// The input is **whitespace-sensitive** and variables are written `?name`:
/// `hr(?p,?v)` parses, `hr(?p, ?v)` does not. There is no wildcard — `_` is an
/// ordinary atom, and a repeated variable is a consistency constraint.
///
/// ### Arguments
///
/// * `input` - The term text to parse, which must be consumed in full.
///
/// ### Returns
///
/// * `Result<Term, Err<Error<&str>>>` - The parsed term, or a parse error.
///
/// ### Example
///
/// ```rust
/// use cbach_language::parser::parse_term;
///
/// let template = parse_term("hr(?p,?v)").unwrap();
/// assert_eq!(template.functor(), "hr");
/// assert!(!template.is_closed());
///
/// // Nesting is not a term, and must not silently truncate to the atom `f`.
/// assert!(parse_term("f(g(a))").is_err());
/// ```
pub fn parse_term<'a>(input: &'a str) -> Result<Term, Err<Error<&'a str>>> {
    // `all_consuming` is load-bearing: bare `term` is `alt((compound, bare_atom))`,
    // so `f(g(a))` would otherwise succeed as the atom `f` with `(g(a))` left over.
    match all_consuming(term::term).parse(input) {
        Ok(("", parsed)) => Ok(parsed),
        Ok((_, _)) => Err(Err::Error(Error::new(input, ErrorKind::Complete))),
        Err(err) => Err(err),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::action::Action;

    #[test]
    fn parse_should_produce_an_agent_from_text() {
        assert_eq!(
            parse("tell(token)"),
            Ok(Agent::Primitive(Action::tell("token".into())))
        );
    }

    #[test]
    fn parse_should_return_an_error_for_invalid_input() {
        assert!(parse("tell(token)@").is_err());
    }

    #[test]
    fn parse_should_handle_a_structured_agent() {
        // tell(person(Namur,20)) ; ask(person(?n,20))
        let res = parse("tell(person(Namur,20));ask(person(?n,20))");
        assert!(matches!(res, Ok(Agent::Seq(_, _))), "got {res:?}");
    }

    #[test]
    fn parse_should_reject_an_uppercase_functor() {
        assert!(parse("tell(F(a))").is_err());
    }

    #[test]
    fn parse_should_reject_empty_parentheses() {
        assert!(parse("tell(f())").is_err());
    }

    #[test]
    fn parse_term_should_parse_a_bare_atom() {
        assert_eq!(parse_term("namur"), Ok(Term::atom("namur")));
    }

    #[test]
    fn parse_term_should_parse_a_compound_with_variables() {
        use cbach_core::model::term::Leaf;
        assert_eq!(
            parse_term("hr(?p,?v)"),
            Ok(Term::new("hr", vec![Leaf::var("p"), Leaf::var("v")]))
        );
    }

    #[test]
    fn parse_term_should_reject_a_nested_term_rather_than_truncating_it() {
        // The trap `all_consuming` closes: without it this yields the atom `f`.
        assert!(parse_term("f(g(a))").is_err());
    }

    #[test]
    fn parse_term_should_reject_trailing_input() {
        assert!(parse_term("hr(?p,?v);tell(a)").is_err());
    }

    #[test]
    fn parse_term_should_reject_a_space_inside_a_compound() {
        // The grammar is whitespace-sensitive; callers must normalise first.
        assert!(parse_term("hr(?p, ?v)").is_err());
    }

    #[test]
    fn parse_term_should_not_treat_underscore_as_a_wildcard() {
        use cbach_core::model::term::Leaf;
        // `_` is an ordinary atom, so the term is closed — it matches only a
        // stored tuple whose first field is literally `_`.
        let parsed = parse_term("hr(_,?v)").unwrap();
        assert_eq!(parsed.args[0], Leaf::atom("_"));
    }
}