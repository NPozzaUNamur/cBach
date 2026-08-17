use nom::{
    IResult, Parser, Err,
    branch::alt,
    bytes::complete::{tag, take_while},
    error::{Error, ErrorKind},
    multi::separated_list1,
    sequence::{delimited, preceded},
};
use regex::Regex;

use cbach_core::model::term::{Leaf, Term};

use super::media::token;

// An atom bareword: a run of letters, digits and underscores (capitals and a
// leading digit are allowed, unlike a functor).
fn bareword<'a>(input: &'a str) -> IResult<&'a str, &'a str> {
    Regex::new(r"^[A-Za-z0-9_]+")
        .unwrap()
        .find(input)
        .map(|m| (&input[m.end()..], m.as_str()))
        .ok_or(Err::Error(Error::new(input, ErrorKind::RegexpFind)))
}

// A variable name (after the `?`).
fn var_name<'a>(input: &'a str) -> IResult<&'a str, &'a str> {
    Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*")
        .unwrap()
        .find(input)
        .map(|m| (&input[m.end()..], m.as_str()))
        .ok_or(Err::Error(Error::new(input, ErrorKind::RegexpFind)))
}

// A quoted atom `"…"` with arbitrary content (no escapes).
fn quoted<'a>(input: &'a str) -> IResult<&'a str, &'a str> {
    delimited(tag("\""), take_while(|c| c != '"'), tag("\"")).parse(input)
}

// `var` is reserved (the `bach!` value-splice keyword): rejected as a bareword
// atom or a functor (a quoted `"var"` is still allowed).
fn reject_reserved<'a>(name: &str, input: &'a str) -> Result<(), Err<Error<&'a str>>> {
    if name == "var" {
        Err(Err::Error(Error::new(input, ErrorKind::Verify)))
    } else {
        Ok(())
    }
}

// An atom string: a quoted body, or a bareword that is not the reserved `var`.
fn atom_name<'a>(input: &'a str) -> IResult<&'a str, &'a str> {
    if let Ok((rest, name)) = quoted(input) {
        return Ok((rest, name));
    }
    let (rest, name) = bareword(input)?;
    reject_reserved(name, input)?;
    Ok((rest, name))
}

// A field: `?name` or an atom. Also the form of a blackboard id (a location).
pub(crate) fn leaf<'a>(input: &'a str) -> IResult<&'a str, Leaf> {
    if input.starts_with('?') {
        let (rest, name) = preceded(tag("?"), var_name).parse(input)?;
        return Ok((rest, Leaf::var(name)));
    }
    atom_name(input).map(|(rest, name)| (rest, Leaf::atom(name)))
}

// `functor(field, …)`
fn compound<'a>(input: &'a str) -> IResult<&'a str, Term> {
    let (rest, functor) = token(input)?;
    reject_reserved(functor, input)?;
    let (rest, args) =
        delimited(tag("("), separated_list1(tag(","), leaf), tag(")")).parse(rest)?;
    Ok((rest, Term::new(functor, args)))
}

// A bare atom at the top level → the arity-0 tuple.
fn bare_atom<'a>(input: &'a str) -> IResult<&'a str, Term> {
    atom_name(input).map(|(rest, name)| (rest, Term::atom(name)))
}

/// Parse a single term (a compound or a bare atom; never a bare `?var`).
pub(crate) fn term<'a>(input: &'a str) -> IResult<&'a str, Term> {
    alt((compound, bare_atom)).parse(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_should_parse_a_bare_atom_as_arity_zero() {
        assert_eq!(term("alice"), Ok(("", Term::atom("alice"))));
        assert_eq!(term("Namur"), Ok(("", Term::atom("Namur"))));
        assert_eq!(term("20"), Ok(("", Term::atom("20"))));
    }

    #[test]
    fn term_should_parse_a_quoted_atom() {
        assert_eq!(term("\"hello world\""), Ok(("", Term::atom("hello world"))));
    }

    #[test]
    fn term_should_parse_a_structured_term() {
        assert_eq!(
            term("person(Namur,20)"),
            Ok(("", Term::new("person", vec![Leaf::atom("Namur"), Leaf::atom("20")])))
        );
    }

    #[test]
    fn term_should_parse_a_variable_field() {
        assert_eq!(
            term("heat(?city,20)"),
            Ok(("", Term::new("heat", vec![Leaf::var("city"), Leaf::atom("20")])))
        );
    }

    #[test]
    fn term_should_reject_a_nested_term() {
        // `f(g(a))` is not flat: `f` parses as a bare atom, leaving `(g(a))`.
        assert_eq!(term("f(g(a))"), Ok(("(g(a))", Term::atom("f"))));
    }

    #[test]
    fn term_should_reject_a_bare_variable() {
        // A bare `?x` is not a term (only a field can be a variable).
        assert!(term("?x").is_err());
    }

    #[test]
    fn term_should_parse_a_lowercase_word_without_parens_as_an_atom() {
        assert_eq!(term("weather"), Ok(("", Term::atom("weather"))));
    }

    #[test]
    fn term_should_reject_the_reserved_var_keyword() {
        assert!(term("var").is_err());
        assert!(term("var(x)").is_err());
        // `var` as a field makes the compound fail, so `f` falls back to a bare
        // atom (the leftover `(var)` then fails at the primitive level).
        assert_eq!(term("f(var)"), Ok(("(var)", Term::atom("f"))));
    }

    #[test]
    fn term_should_allow_a_quoted_var_atom() {
        assert_eq!(term("\"var\""), Ok(("", Term::atom("var"))));
    }
}
