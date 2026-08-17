use nom::{
    IResult, Parser, Err,
    error::{Error, ErrorKind},
    sequence::delimited, bytes::tag,
    combinator::{opt, complete, all_consuming}
};

use cbach_core::model::agent::Agent;

use crate::model::literal;

/// Parses an agent expression from the input string.
/// It handles the following operators: `;`, `||`, and `+`.
///
/// ### Arguments
///
/// * `input` - A string slice that holds the agent to be parsed.
///
/// ### Returns
///
/// * `IResult<&str, Agent>` - A result containing the remaining input and the parsed agent.
///
/// ### Exemples
///
/// `agent(tell(token1);tell(token2)||tell(token3)+tell(token4))`
///
///  ̀``Agent::Choice(
///       Box::new(Agent::Par(
///           Box::new(Agent::Seq(
///               Box::new(Agent::Primitive(Action::tell("token1".into()))),
///               Box::new(Agent::Primitive(Action::tell("token2".into())))
///           )),
///           Box::new(Agent::Primitive(Action::tell("token3".into())))
///       )),
///       Box::new(Agent::Primitive(Action::tell("token4".into())))
///  )```
fn agent<'a>(input: &'a str) -> IResult<&'a str, Agent> { composition_choice(input) }

fn composition_choice<'a>(input: &'a str) -> IResult<&'a str, Agent> {
    (composition_para, complete(opt((tag(literal::CHOICE), composition_choice)))).parse(input).map(
        |(next_input, (agi, next))| match next {
            None => (next_input, agi),
            Some((_, agii)) => (next_input, Agent::Choice(Box::new(agi), Box::new(agii)))
        }
    )
}

fn composition_para<'a>(input: &'a str) -> IResult<&'a str, Agent> {
    (composition_seq, complete(opt((tag(literal::PARALLELE), composition_para)))).parse(input).map(
        |(next_input, (agi, next))| match next {
            None => (next_input, agi),
            Some((_, agii)) => (next_input, Agent::Par(Box::new(agi), Box::new(agii)))
        }
    )
}

fn composition_seq<'a>(input: &'a str) -> IResult<&'a str, Agent> {
    (simple_agent, complete(opt((tag(literal::SEQUENCE), composition_seq)))).parse(input).map(
        |(next_input, (agi, next))| match next {
            None => (next_input, agi),
            Some((_, agii)) => (next_input, Agent::Seq(Box::new(agi), Box::new(agii)))
        }
    )
}

fn simple_agent<'a>(input: &'a str) -> IResult<&'a str, Agent> {
    super::primitive::primitive(input)
        .or_else(|_| super::primitive::wait(input))
        .or_else(|_| parenthesized_agent(input))
}

fn parenthesized_agent<'a>(input: &'a str) -> IResult<&'a str, Agent> {
    delimited(tag("("), agent, tag(")")).parse(input)
}


/// Parses an agent expression from the input string.
///
/// This function serves as the entry point for parsing an agent expression,
/// delegating the actual parsing to the `agent` function and ensuring that the entire input is consumed.
///
/// ### Arguments
///
/// * `input` - A string slice that holds the agent to be parsed.
///
/// ### Returns
///
/// * `Result<Agent, Err<Error<&str>>>` - A result containing the parsed agent.
///
/// ### Errors
///
/// * Returns `Err::Error` if the input could not be parsed as an agent expression or if the entire input was not consumed.
pub(crate) fn parse_agent<'a>(input: &'a str) -> Result<Agent, Err<Error<&'a str>>> {
    match all_consuming(agent).parse(input) {
        Ok(("", expr)) => Ok(expr),
        Ok((_, _)) => Err(Err::Error(Error::new(input, ErrorKind::Complete))),
        Err(err) => Err(err)
    }
}


/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::action::Action;

    // Build an `Agent::Primitive(Action::tell(token))` — every test agent below
    // is composed from tell primitives.
    fn tell(token: &str) -> Agent {
        Agent::Primitive(Action::tell(token.into()))
    }

    // Not supported in scala version too
    // #[test]
    // fn the_parser_should_be_able_to_parse_an_empty_agent() {
    //     let res = agent("");
    //     assert_eq!(res, Ok(("", Agent::Empty)));
    // }

    #[test]
    fn the_parser_should_be_able_to_parse_a_simple_agent() {
        let res = parse_agent("tell(token)");
        assert_eq!(res, Ok(tell("token")));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_a_simple_agent_in_brackets() {
        let res = parse_agent("(tell(token))");
        assert_eq!(res, Ok(tell("token")));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_sequence_operator() {
        let res = parse_agent("tell(token1);tell(token2)");
        let expect_res = Ok(Agent::Seq(
            Box::new(tell("token1")),
            Box::new(tell("token2"))
        ));
        assert_eq!(res, expect_res);
    }

    #[test]
    fn the_parser_should_be_able_to_parse_parallel_operator() {
        let res = parse_agent("tell(token1)||tell(token2)");
        assert_eq!(res, Ok(Agent::Par(
            Box::new(tell("token1")),
            Box::new(tell("token2"))
        )));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_choice_operator() {
        let res = parse_agent("tell(token1)+tell(token2)");
        assert_eq!(res, Ok(Agent::Choice(
            Box::new(tell("token1")),
            Box::new(tell("token2"))
        )));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_multiple_operators() {
        let res = parse_agent("tell(token1)||tell(token2)||tell(token3)");
        assert_eq!(res, Ok(Agent::Par(
            Box::new(tell("token1")),
            Box::new(Agent::Par(
                Box::new(tell("token2")),
                Box::new(tell("token3"))
            ))
        )));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_nested_operators() {
        let res1 = parse_agent("tell(token1);tell(token2)||tell(token3)+tell(token4)");
        assert_eq!(res1, Ok(Agent::Choice(
            Box::new(Agent::Par(
                Box::new(Agent::Seq(
                    Box::new(tell("token1")),
                    Box::new(tell("token2"))
                )),
                Box::new(tell("token3"))
            )),
            Box::new(tell("token4"))
        )));

        let res2 = parse_agent("tell(token1)+tell(token2)||tell(token3);tell(token4)");
        assert_eq!(res2, Ok(Agent::Choice(
            Box::new(tell("token1")),
            Box::new(Agent::Par(
                Box::new(tell("token2")),
                Box::new(Agent::Seq(
                    Box::new(tell("token3")),
                    Box::new(tell("token4"))
                ))
            ))
        )));
    }

    #[test]
    fn the_parser_should_refuse_hallucinate_operator() {
        let res = parse_agent("tell(token1)??tell(token2)");
        assert!(matches!(res, Err(_)));
    }

    #[test]
    fn the_parser_should_refuse_hallucinate_token() {
        let res = parse_agent("tell(token1)@");
        assert!(matches!(res, Err(_)));
    }

}