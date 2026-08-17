//! Parser for a [`TimeSpec`]: the time value inside a `{…}` suffix or a `wait(…)`.
//!
//! Grammar:
//!
//! ```text
//! timevalue = duration | var
//! duration  = INTEGER unit                 (unit ∈ ms | s | m | h)
//! var       = "?" name
//! ```
//!
//! A duration is normalised to **milliseconds** — `5s` → `Duration(5000)`. The
//! unit is required: a bare integer is rejected, so a duration is never ambiguous.
//! A variable resolves (through the agent's substitution) to an integer count of
//! milliseconds at execution.

use nom::{
    IResult, Parser, Err,
    branch::alt,
    bytes::complete::{tag, take_while1},
    combinator::value,
    error::{Error, ErrorKind},
    sequence::preceded,
};

use cbach_core::model::time::TimeSpec;

use crate::model::literal;

// A run of ASCII digits.
fn digits<'a>(input: &'a str) -> IResult<&'a str, &'a str> {
    take_while1(|c: char| c.is_ascii_digit()).parse(input)
}

// A unit suffix (`ms`/`s`/`m`/`h`), returning its value in milliseconds. `ms` is
// tried before `m` so the longer unit wins.
fn unit<'a>(input: &'a str) -> IResult<&'a str, u64> {
    let mut ordered = literal::UNITS;
    ordered.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    for (name, millis) in ordered {
        if let Ok((rest, ms)) = value(millis, tag::<_, _, Error<&str>>(name)).parse(input) {
            return Ok((rest, ms));
        }
    }
    Err(Err::Error(Error::new(input, ErrorKind::Tag)))
}

// A variable name (after the `?`).
fn var_name<'a>(input: &'a str) -> IResult<&'a str, &'a str> {
    take_while1(|c: char| c.is_ascii_alphanumeric() || c == '_').parse(input)
}

/// Parse a time value: a unit-bearing duration (normalised to ms) or a variable.
pub(crate) fn timevalue<'a>(input: &'a str) -> IResult<&'a str, TimeSpec> {
    alt((duration, variable)).parse(input)
}

fn duration<'a>(input: &'a str) -> IResult<&'a str, TimeSpec> {
    let (rest, number) = digits(input)?;
    let (rest, factor) = unit(rest)?;
    let count: u64 = number
        .parse()
        .map_err(|_| Err::Error(Error::new(input, ErrorKind::Digit)))?;
    Ok((rest, TimeSpec::Duration(count.saturating_mul(factor))))
}

fn variable<'a>(input: &'a str) -> IResult<&'a str, TimeSpec> {
    preceded(tag("?"), var_name).parse(input).map(|(rest, name)| (rest, TimeSpec::var(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timevalue_should_parse_each_unit_into_milliseconds() {
        assert_eq!(timevalue("200ms"), Ok(("", TimeSpec::Duration(200))));
        assert_eq!(timevalue("5s"), Ok(("", TimeSpec::Duration(5_000))));
        assert_eq!(timevalue("2m"), Ok(("", TimeSpec::Duration(120_000))));
        assert_eq!(timevalue("1h"), Ok(("", TimeSpec::Duration(3_600_000))));
    }

    #[test]
    fn timevalue_should_prefer_ms_over_m() {
        // `5ms` must be 5 milliseconds, not 5 minutes with a trailing `s`.
        assert_eq!(timevalue("5ms"), Ok(("", TimeSpec::Duration(5))));
    }

    #[test]
    fn timevalue_should_parse_a_variable() {
        assert_eq!(timevalue("?d"), Ok(("", TimeSpec::var("d"))));
    }

    #[test]
    fn timevalue_should_reject_a_bare_integer() {
        assert!(timevalue("5").is_err());
    }

    #[test]
    fn timevalue_should_reject_an_unknown_unit() {
        assert!(timevalue("5w").is_err());
    }
}
