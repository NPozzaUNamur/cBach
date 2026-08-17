use nom::{
    IResult, Parser, Err,
    branch::alt,
    character::complete::u32 as parse_u32,
    combinator::{complete, opt, value},
    error::{Error, ErrorKind},
    sequence::{delimited, preceded, terminated},
    bytes::tag,
};

use cbach_core::model::{action::{Action, Primitive}, agent::Agent, term::Leaf, time::TimeSpec};

use crate::model::literal;
use super::term::{leaf, term};
use super::time::timevalue;

// The primitive keyword (bare — the `(` follows the optional timing suffix).
fn keyword<'a>(input: &'a str) -> IResult<&'a str, Primitive> {
    alt((
        value(Primitive::Tell, tag(literal::TELL)),
        value(Primitive::Nask, tag(literal::NASK)),
        value(Primitive::Ask, tag(literal::ASK)),
        value(Primitive::Get, tag(literal::GET)),
    ))
    .parse(input)
}

fn timing<'a>(input: &'a str) -> IResult<&'a str, Option<TimeSpec>> {
    opt(complete(delimited(tag(literal::TIME_OPEN), timevalue, tag(literal::TIME_CLOSE))))
        .parse(input)
}

fn multiplicity<'a>(input: &'a str) -> IResult<&'a str, u32> {
    let (rest, parsed) =
        opt(delimited(tag(literal::MULT_OPEN), parse_u32, tag(literal::MULT_CLOSE))).parse(input)?;
    match parsed {
        None => Ok((rest, 1)),
        Some(0) => Err(Err::Error(Error::new(input, ErrorKind::Verify))),
        Some(m) => Ok((rest, m)),
    }
}


fn location<'a>(input: &'a str) -> IResult<&'a str, Option<Leaf>> {
    opt(complete(preceded(tag(literal::AT), leaf))).parse(input)
}

/// Parses a `wait(d)` time agent.
pub(crate) fn wait<'a>(input: &'a str) -> IResult<&'a str, Agent> {
    preceded(tag(literal::WAIT_OPEN), terminated(timevalue, tag(")")))
        .parse(input)
        .map(|(rest, timing)| (rest, Agent::Wait(timing)))
}

/// Parses a primitive expression from the input string.
///
/// The grammar is
/// `keyword ("{" TIMEVALUE "}")? "(" TERM ("[" INTEGER "]")? ")" ("@" BBID)?`, where
/// `BBID` is an atom or a variable, `TIMEVALUE` is a unit-bearing duration or a
/// variable, and the bracketed `INTEGER ≥ 1` is the multiplicity (absent ⇒ 1).
/// Without the timing suffix the primitive is untimed; without the location it
/// targets the service's default blackboard.
///
/// The primitive is produced as an [`Agent::Primitive`] wrapping the matching
/// [`Action`].
///
/// ### Arguments
///
/// * `input` - A string slice that holds the input to be parsed.
///
/// ### Returns
///
/// * `IResult<&str, Agent>` - A result containing the remaining input and the parsed agent,
///   or an error if no primitive could be parsed.
///
pub(crate) fn primitive<'a>(input: &'a str) -> IResult<&'a str, Agent> {
    let (rest, primitive) = keyword(input)?;
    let (rest, timing) = timing(rest)?;
    let (rest, (media, multiplicity)) =
        delimited(tag("("), (term, multiplicity), tag(")")).parse(rest)?;
    let (rest, location) = location(rest)?;
    Ok((rest, Agent::Primitive(Action { primitive, media, location, timing, multiplicity })))
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use nom::Err;

    #[test]
    fn the_parser_should_be_able_to_parse_a_tell_primitive() {
        let res = primitive("tell(token)");
        assert_eq!(res, Ok(("", Agent::Primitive(Action::tell("token".into())))));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_an_ask_primitive() {
        let res = primitive("ask(token)");
        assert_eq!(res, Ok(("", Agent::Primitive(Action::ask("token".into())))));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_a_get_primitive() {
        let res = primitive("get(token)");
        assert_eq!(res, Ok(("", Agent::Primitive(Action::get("token".into())))));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_a_nask_primitive() {
        let res = primitive("nask(token)");
        assert_eq!(res, Ok(("", Agent::Primitive(Action::nask("token".into())))));
    }

    #[test]
    fn the_parser_should_refuse_hallucinate_primitives() {
        let res = primitive("non(token)");
        assert!(matches!(res, Err(Err::Error(_))));
    }

    // --- timing (the optional `{timevalue}` suffix) ---

    #[test]
    fn the_parser_should_parse_a_primitive_without_a_timing() {
        let (_, agent) = primitive("ask(token)").unwrap();
        assert_eq!(agent, Agent::Primitive(Action::ask("token".into())));
    }

    #[test]
    fn the_parser_should_parse_a_duration_timing() {
        let res = primitive("ask{5s}(token)");
        assert_eq!(
            res,
            Ok(("", Agent::Primitive(Action::ask("token".into()).timed(TimeSpec::millis(5_000)))))
        );
    }

    #[test]
    fn the_parser_should_parse_a_variable_timing() {
        let res = primitive("get{?d}(token)");
        assert_eq!(
            res,
            Ok(("", Agent::Primitive(Action::get("token".into()).timed(TimeSpec::var("d")))))
        );
    }

    #[test]
    fn the_parser_should_parse_a_timing_and_a_location_together() {
        let res = primitive("tell{200ms}(token)@zone_a");
        assert_eq!(
            res,
            Ok((
                "",
                Agent::Primitive(
                    Action::tell_at("token".into(), Leaf::atom("zone_a"))
                        .timed(TimeSpec::millis(200))
                )
            ))
        );
    }

    #[test]
    fn the_parser_should_reject_an_empty_timing() {
        assert!(primitive("ask{}(token)").is_err());
    }

    // --- multiplicity (the optional `[m]` suffix on the medium) ---

    #[test]
    fn the_parser_should_default_to_multiplicity_one() {
        let (_, agent) = primitive("get(token)").unwrap();
        assert_eq!(agent, Agent::Primitive(Action::get("token".into())));
    }

    #[test]
    fn the_parser_should_parse_a_multiplicity() {
        let res = primitive("get(token[3])");
        assert_eq!(res, Ok(("", Agent::Primitive(Action::get("token".into()).dense(3)))));
    }

    #[test]
    fn the_parser_should_parse_a_multiplicity_on_a_variable_template() {
        use cbach_core::model::term::Term;
        let res = primitive("ask(item(?x)[2])");
        assert_eq!(
            res,
            Ok((
                "",
                Agent::Primitive(Action::ask(Term::new("item", vec![Leaf::var("x")])).dense(2))
            ))
        );
    }

    #[test]
    fn the_parser_should_reject_a_zero_multiplicity() {
        assert!(primitive("get(token[0])").is_err());
    }

    #[test]
    fn the_parser_should_reject_a_non_numeric_multiplicity() {
        assert!(primitive("get(token[x])").is_err());
    }

    #[test]
    fn the_parser_should_parse_timing_multiplicity_and_location_together() {
        let res = primitive("get{5s}(token[3])@zone_a");
        assert_eq!(
            res,
            Ok((
                "",
                Agent::Primitive(
                    Action::get_at("token".into(), Leaf::atom("zone_a"))
                        .timed(TimeSpec::millis(5_000))
                        .dense(3)
                )
            ))
        );
    }

    // --- wait ---

    #[test]
    fn the_parser_should_parse_a_wait_with_a_duration() {
        assert_eq!(wait("wait(5s)"), Ok(("", Agent::Wait(TimeSpec::millis(5_000)))));
    }

    #[test]
    fn the_parser_should_parse_a_wait_with_a_variable() {
        assert_eq!(wait("wait(?d)"), Ok(("", Agent::Wait(TimeSpec::var("d")))));
    }

    #[test]
    fn the_parser_should_reject_a_wait_without_a_time() {
        assert!(wait("wait()").is_err());
    }

    // --- location (the optional `@bbid` suffix) ---

    #[test]
    fn the_parser_should_parse_a_primitive_without_a_location() {
        let (_, agent) = primitive("tell(token)").unwrap();
        assert_eq!(agent, Agent::Primitive(Action::tell("token".into())));
    }

    #[test]
    fn the_parser_should_parse_an_atom_location() {
        let res = primitive("tell(token)@zone_a");
        assert_eq!(
            res,
            Ok(("", Agent::Primitive(Action::tell_at("token".into(), Leaf::atom("zone_a")))))
        );
    }

    #[test]
    fn the_parser_should_parse_a_variable_location() {
        let res = primitive("get(token)@?bb");
        assert_eq!(
            res,
            Ok(("", Agent::Primitive(Action::get_at("token".into(), Leaf::var("bb")))))
        );
    }

    #[test]
    fn the_parser_should_parse_a_location_on_every_primitive() {
        use cbach_core::model::term::Leaf;
        for (source, expected) in [
            ("tell(t)@bb", Primitive::Tell),
            ("ask(t)@bb", Primitive::Ask),
            ("nask(t)@bb", Primitive::Nask),
            ("get(t)@bb", Primitive::Get),
        ] {
            let (_, agent) = primitive(source).unwrap();
            assert_eq!(
                agent,
                Agent::Primitive(Action::located(expected, "t".into(), Leaf::atom("bb")))
            );
        }
    }

    #[test]
    fn the_parser_should_parse_a_location_on_a_structured_term() {
        use cbach_core::model::term::{Leaf, Term};
        let res = primitive("tell(person(Namur,20))@zone_a");
        assert_eq!(
            res,
            Ok((
                "",
                Agent::Primitive(Action::tell_at(
                    Term::new("person", vec![Leaf::atom("Namur"), Leaf::atom("20")]),
                    Leaf::atom("zone_a")
                ))
            ))
        );
    }

    #[test]
    fn the_parser_should_not_consume_an_at_without_a_blackboard_id() {
        // The `@` is left unconsumed rather than swallowed: the location is absent.
        let res = primitive("tell(token)@");
        assert_eq!(res, Ok(("@", Agent::Primitive(Action::tell("token".into())))));
    }

    #[test]
    fn the_parser_should_parse_a_structured_primitive() {
        use cbach_core::model::term::{Leaf, Term};
        let res = primitive("tell(person(Namur,20))");
        assert_eq!(
            res,
            Ok((
                "",
                Agent::Primitive(Action::tell(Term::new(
                    "person",
                    vec![Leaf::atom("Namur"), Leaf::atom("20")]
                )))
            ))
        );
    }

    #[test]
    fn the_parser_should_parse_a_primitive_with_a_variable() {
        let res = primitive("ask(parent(?child,bob))");
        assert!(matches!(
            res,
            Ok(("", Agent::Primitive(Action { primitive: Primitive::Ask, .. })))
        ));
    }

}