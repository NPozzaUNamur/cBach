use nom::{
    IResult, Err,
    error::{Error, ErrorKind}
};
use regex::{Regex};

/// Parses a token from the input string using a regular expression.
/// Note that the token must start with a lowercase letter and can contain any number of letters, digits, and underscores.
/// It must be on the first position of the input string.
///
/// ### Arguments
///
/// * `input` - A string slice that holds the input to be parsed.
///
/// ### Returns
///
/// * `IResult<&str, &str>` - A result containing the remaining input and the parsed token
///
/// ### Errors
///
/// * Returns `Err::Error` if the input does not match the regular expression for a valid token.
///
pub(crate) fn token<'a>(input: &'a str) -> IResult<&'a str, &'a str> {
    Regex::new(r"^[a-z][a-zA-Z0-9_]*").unwrap().find(input).map(
        |m| (&input[m.end()..], m.as_str())
    ).ok_or(Err::Error(Error::new(input, ErrorKind::RegexpFind)))
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parser_should_be_able_to_parse_a_token() {
        let res = token("token");
        assert_eq!(res, Ok(("", "token")));
    }

    #[test]
    fn the_parser_should_be_able_to_parse_a_token_with_capital_character_and_number() {
        let res = token("tOkEN12E");
        assert_eq!(res, Ok(("", "tOkEN12E")));
    }

    #[test]
    fn the_parser_should_refuse_token_with_special_character() {
        let res = token("tOkEN12E@");
        assert_eq!(res, Ok(("@", "tOkEN12E")));
    }

    #[test]
    fn the_parser_should_refuse_token_with_first_character_as_number() {
        let res = token("7oken");
        assert_eq!(res, Err(Err::Error(Error::new("7oken", ErrorKind::RegexpFind))));
    }

    #[test]
    fn the_parser_should_refuse_token_with_first_character_as_capitals() {
        let res = token("Token");
        assert_eq!(res, Err(Err::Error(Error::new("Token", ErrorKind::RegexpFind))));
    }

}