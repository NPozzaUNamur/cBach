use crate::model::{
    action::{Action, Primitive},
    agent::Agent,
    agent_resolving::AgentResolving,
    coordination_error::CoordinationError,
    matching::Bindings,
    reply::Reply,
    term::{Leaf, Term},
    time::TimeSpec,
};

pub trait FromBytes: Sized {

    /// Decode a structure from its bytes array representation
    ///
    /// ### Arguments
    /// - `bytes`: Byte arrays representing the structure instance
    ///
    /// ### Result
    /// - `Self`: New instance of the attached structure instance
    ///
    /// ### Error
    /// An error can be raised if encoded data isn't well formed or decoded data isn't valid.
    ///
    fn from_bytes(bytes: &[u8]) -> Result<Self, String>;
}

// Read a u16-length-prefixed UTF-8 string, returning it and the bytes consumed.
fn read_str(bytes: &[u8]) -> Result<(Box<str>, usize), String> {
    if bytes.len() < 2 {
        return Err("buffer too short for length".into());
    }
    let len = u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
    if bytes.len() < 2 + len {
        return Err("buffer too short for string".into());
    }
    let value = str::from_utf8(&bytes[2..2 + len]).map_err(|_| "invalid UTF-8")?;
    Ok((Box::from(value), 2 + len))
}

// Decode a leaf field (tag 0 = atom, 1 = var), returning it and bytes consumed.
fn decode_leaf(bytes: &[u8]) -> Result<(Leaf, usize), String> {
    let (&tag, rest) = bytes.split_first().ok_or("empty buffer for leaf")?;
    let (name, used) = read_str(rest)?;
    match tag {
        0 => Ok((Leaf::Atom(name), 1 + used)),
        1 => Ok((Leaf::Var(name), 1 + used)),
        _ => Err("invalid leaf tag".into()),
    }
}

fn decode_term(bytes: &[u8]) -> Result<(Term, usize), String> {
    let (functor, fused) = read_str(bytes)?;
    let after_functor = &bytes[fused..];
    if after_functor.len() < 2 {
        return Err("buffer too short for arity".into());
    }
    let arity = u16::from_be_bytes([after_functor[0], after_functor[1]]) as usize;
    let mut offset = fused + 2;
    let mut args = Vec::with_capacity(arity);
    for _ in 0..arity {
        let (leaf, used) = decode_leaf(&bytes[offset..])?;
        offset += used;
        args.push(leaf);
    }
    Ok((Term { functor, args }, offset))
}

impl FromBytes for Term {
    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        decode_term(bytes).map(|(term, _)| term)
    }
}

fn decode_location(bytes: &[u8]) -> Result<(Option<Leaf>, usize), String> {
    let (&present, rest) = bytes.split_first().ok_or("empty buffer for location")?;
    match present {
        0 => Ok((None, 1)),
        1 => decode_leaf(rest).map(|(leaf, used)| (Some(leaf), 1 + used)),
        _ => Err("invalid location presence byte".into()),
    }
}

fn decode_time(bytes: &[u8]) -> Result<(TimeSpec, usize), String> {
    let (&tag, rest) = bytes.split_first().ok_or("empty buffer for time")?;
    match tag {
        0 => {
            if rest.len() < 8 {
                return Err("buffer too short for duration".into());
            }
            let ms = u64::from_be_bytes(rest[..8].try_into().unwrap());
            Ok((TimeSpec::Duration(ms), 1 + 8))
        }
        1 => read_str(rest).map(|(name, used)| (TimeSpec::Var(name), 1 + used)),
        _ => Err("invalid time tag".into()),
    }
}

fn decode_timing(bytes: &[u8]) -> Result<(Option<TimeSpec>, usize), String> {
    let (&present, rest) = bytes.split_first().ok_or("empty buffer for timing")?;
    match present {
        0 => Ok((None, 1)),
        1 => decode_time(rest).map(|(time, used)| (Some(time), 1 + used)),
        _ => Err("invalid timing presence byte".into()),
    }
}

impl FromBytes for Action {

    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (&tag, rest) = bytes.split_first().ok_or("empty buffer for action")?;
        let (media, media_used) = decode_term(rest)?;
        let (location, location_used) = decode_location(&rest[media_used..])?;
        let after_location = &rest[media_used + location_used..];
        let (timing, timing_used) = decode_timing(after_location)?;
        let multiplicity_bytes = &after_location[timing_used..];
        if multiplicity_bytes.len() < 4 {
            return Err("buffer too short for multiplicity".into());
        }
        let multiplicity = u32::from_be_bytes(multiplicity_bytes[..4].try_into().unwrap());
        let primitive = match tag {
            0 => Primitive::Tell,
            1 => Primitive::Ask,
            2 => Primitive::Nask,
            3 => Primitive::Get,
            _ => return Err("invalid action tag".into()),
        };
        Ok(Action { primitive, media, location, timing, multiplicity })
    }
}

fn split_framed_pair(rest: &[u8]) -> Result<(&[u8], &[u8]), String> {
    if rest.len() < 4 {
        return Err("Buffer too short for subtree length".into());
    }
    let left_len = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
    let body = &rest[4..];
    if body.len() < left_len {
        return Err("Buffer too short for left subtree".into());
    }
    Ok((&body[..left_len], &body[left_len..]))
}

impl FromBytes for Agent {

    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (tag, rest) = bytes.split_first().ok_or("Empty buffer for Agent")?;

        match tag {
            0 => Ok(Agent::Primitive(Action::from_bytes(rest)?)),
            1 | 2 | 3 => {
                let (left, right) = split_framed_pair(rest)?;
                let left = Box::new(Agent::from_bytes(left)?);
                let right = Box::new(Agent::from_bytes(right)?);
                Ok(match tag {
                    1 => Agent::Seq(left, right),
                    2 => Agent::Par(left, right),
                    _ => Agent::Choice(left, right),
                })
            }
            4 => Ok(Agent::Wait(decode_time(rest)?.0)),
            _ => Err("Invalid Agent node tag".into()),
        }
    }
}

impl FromBytes for AgentResolving {

    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 2 {
            return Err("buffer too short for binding count".into());
        }
        let count = u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
        let mut offset = 2;
        let mut bindings = Bindings::new();
        for _ in 0..count {
            let (var, used) = read_str(&bytes[offset..])?;
            offset += used;
            let (value, used) = read_str(&bytes[offset..])?;
            offset += used;
            bindings.insert(var, value);
        }
        Ok(AgentResolving::new(bindings))
    }
}

impl FromBytes for CoordinationError {

    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (&tag, rest) = bytes.split_first().ok_or("empty buffer for coordination error")?;
        let (message, _) = read_str(rest)?;
        let message = String::from(message);
        match tag {
            0 => Ok(CoordinationError::ActionFailed(message)),
            1 => Ok(CoordinationError::InvalidMedia(message)),
            2 => Ok(CoordinationError::OpenTerm(message)),
            3 => Ok(CoordinationError::Conflict(message)),
            4 => Ok(CoordinationError::UnboundLocation(message)),
            5 => Ok(CoordinationError::Timeout(message)),
            6 => Ok(CoordinationError::UnboundTime(message)),
            7 => Ok(CoordinationError::UnspecifiedError(message)),
            _ => Err("invalid coordination error tag".into()),
        }
    }
}

impl FromBytes for Reply {

    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (&tag, rest) = bytes.split_first().ok_or("empty buffer for reply")?;
        match tag {
            0 => Ok(Reply::Resolved(AgentResolving::from_bytes(rest)?)),
            1 => Ok(Reply::Failed(CoordinationError::from_bytes(rest)?)),
            2 => read_str(rest).map(|(message, _)| Reply::Malformed(message)),
            _ => Err("invalid reply tag".into()),
        }
    }
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::agent_resolving::AgentResolving;
    use crate::protocol::to_bytes::ToBytes;

    fn prim(atom: &str) -> Agent {
        Agent::Primitive(Action::tell(atom.into()))
    }

    // --- term round-trips ---

    fn term_roundtrip(term: Term) {
        let bytes = term.to_bytes();
        assert_eq!(Term::from_bytes(&bytes), Ok(term));
    }

    #[test]
    fn term_should_round_trip_an_atom() {
        term_roundtrip(Term::atom("Namur"));
    }

    #[test]
    fn term_should_round_trip_a_structured_term() {
        term_roundtrip(Term::new("f", vec![Leaf::atom("a"), Leaf::var("x")]));
    }

    #[test]
    fn term_should_reject_an_unknown_leaf_tag() {
        // functor "f", arity 1, then a leaf with tag 9.
        assert!(matches!(Term::from_bytes(&[0, 1, b'f', 0, 1, 9, 0, 0]), Err(_)));
    }

    #[test]
    fn term_should_reject_an_empty_buffer() {
        assert!(matches!(Term::from_bytes(&[]), Err(_)));
    }

    #[test]
    fn term_should_reject_a_truncated_arity() {
        // functor "a", but no arity bytes follow.
        assert!(matches!(Term::from_bytes(&[0, 1, b'a']), Err(_)));
    }

    #[test]
    fn term_should_reject_invalid_utf8() {
        // functor length 1, then a non-UTF-8 byte.
        assert!(matches!(Term::from_bytes(&[0, 1, 0xFF]), Err(_)));
    }

    // --- Action ---

    #[test]
    fn action_should_round_trip_a_structured_term() {
        let action = Action::ask(Term::new("f", vec![Leaf::var("x")]));
        let bytes = action.to_bytes();
        assert_eq!(Action::from_bytes(&bytes), Ok(action));
    }

    #[test]
    fn action_should_round_trip_without_a_location() {
        let action = Action::tell(Term::atom("token"));
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_should_round_trip_an_atom_location() {
        let action = Action::tell_at(Term::atom("token"), Leaf::atom("zone_a"));
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_should_round_trip_a_variable_location() {
        let action = Action::get_at(Term::new("f", vec![Leaf::var("x")]), Leaf::var("bb"));
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_should_round_trip_a_duration_timing() {
        let action = Action::tell(Term::atom("token")).timed(TimeSpec::millis(5_000));
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_should_round_trip_a_variable_timing() {
        let action = Action::get(Term::atom("token")).timed(TimeSpec::var("d"));
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_should_round_trip_a_location_and_a_timing_together() {
        let action = Action::ask_at(Term::atom("token"), Leaf::atom("zone_a"))
            .timed(TimeSpec::millis(200));
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_should_round_trip_a_multiplicity() {
        let action = Action::get(Term::atom("token")).dense(3);
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_should_round_trip_multiplicity_timing_and_location_together() {
        let action = Action::get_at(Term::new("f", vec![Leaf::var("x")]), Leaf::atom("zone_a"))
            .timed(TimeSpec::millis(200))
            .dense(5);
        assert_eq!(Action::from_bytes(&action.to_bytes()), Ok(action));
    }

    #[test]
    fn action_decode_should_reject_malformed_buffers() {
        assert!(matches!(Action::from_bytes(&[0, 0]), Err(_)));
        assert!(matches!(Action::from_bytes(&[0, 0, 5]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_a_missing_timing_byte() {
        // tag 0, term "a"/0, location absent (0), then nothing for the timing byte.
        assert!(matches!(Action::from_bytes(&[0, 0, 1, b'a', 0, 0, 0]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_a_truncated_duration() {
        // ...location absent (0), timing present (1), duration tag (0), <8 bytes.
        assert!(matches!(Action::from_bytes(&[0, 0, 1, b'a', 0, 0, 0, 1, 0, 1, 2]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_a_missing_location_byte() {
        // tag 0, term "a"/0, then nothing where the presence byte must be.
        assert!(matches!(Action::from_bytes(&[0, 0, 1, b'a', 0, 0]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_an_invalid_location_presence_byte() {
        assert!(matches!(Action::from_bytes(&[0, 0, 1, b'a', 0, 0, 7]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_an_invalid_timing_presence_byte() {
        // tag 0, term "a"/0, location absent (0), then an invalid timing byte (7).
        assert!(matches!(Action::from_bytes(&[0, 0, 1, b'a', 0, 0, 0, 7]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_a_truncated_multiplicity() {
        // …location absent (0), timing absent (0), then fewer than 4 bytes.
        assert!(matches!(Action::from_bytes(&[0, 0, 1, b'a', 0, 0, 0, 0, 0, 1]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_an_invalid_time_tag() {
        // …location absent (0), timing present (1), then an invalid time tag (5).
        assert!(matches!(Action::from_bytes(&[0, 0, 1, b'a', 0, 0, 0, 1, 5]), Err(_)));
    }

    #[test]
    fn action_decode_should_reject_an_unknown_tag() {
        // A well-formed body (location, timing, multiplicity) with a bad primitive
        // tag, so decoding reaches — and rejects at — the tag.
        let mut bytes = vec![9u8];
        bytes.extend_from_slice(&Term::atom("a").to_bytes());
        bytes.push(0); // no location
        bytes.push(0); // no timing
        bytes.extend_from_slice(&1u32.to_be_bytes()); // multiplicity
        assert!(matches!(Action::from_bytes(&bytes), Err(_)));
    }

    // --- Agent round-trips ---

    #[test]
    fn agent_should_round_trip_a_primitive() {
        let agent = prim("token");
        let bytes = agent.to_bytes();
        assert_eq!(Agent::from_bytes(&bytes), Ok(agent));
    }

    #[test]
    fn agent_should_round_trip_every_primitive_variant() {
        for action in [
            Action::tell("t".into()),
            Action::ask("t".into()),
            Action::nask("t".into()),
            Action::get("t".into()),
        ] {
            let agent = Agent::Primitive(action);
            let bytes = agent.to_bytes();
            assert_eq!(Agent::from_bytes(&bytes), Ok(agent));
        }
    }

    #[test]
    fn agent_should_round_trip_each_operator() {
        for op in [Agent::Seq, Agent::Par, Agent::Choice] {
            let agent = op(Box::new(prim("a")), Box::new(prim("b")));
            let bytes = agent.to_bytes();
            assert_eq!(Agent::from_bytes(&bytes), Ok(agent));
        }
    }

    #[test]
    fn agent_should_round_trip_a_structured_tree() {
        // tell(f(a, ?x)) ; ask(b)
        let agent = Agent::Seq(
            Box::new(Agent::Primitive(Action::tell(Term::new(
                "f",
                vec![Leaf::atom("a"), Leaf::var("x")],
            )))),
            Box::new(Agent::Primitive(Action::ask(Term::atom("b")))),
        );
        let bytes = agent.to_bytes();
        assert_eq!(Agent::from_bytes(&bytes), Ok(agent));
    }

    #[test]
    fn agent_should_round_trip_a_wait() {
        for timing in [TimeSpec::millis(200), TimeSpec::var("d")] {
            let agent = Agent::Wait(timing);
            assert_eq!(Agent::from_bytes(&agent.to_bytes()), Ok(agent));
        }
    }

    #[test]
    fn agent_should_round_trip_a_timed_primitive_in_a_tree() {
        // ask{5000ms}(x) + wait(1000ms)
        let agent = Agent::Choice(
            Box::new(Agent::Primitive(Action::ask("x".into()).timed(TimeSpec::millis(5_000)))),
            Box::new(Agent::Wait(TimeSpec::millis(1_000))),
        );
        assert_eq!(Agent::from_bytes(&agent.to_bytes()), Ok(agent));
    }

    #[test]
    fn agent_should_reject_an_unknown_node_tag() {
        assert!(matches!(Agent::from_bytes(&[0xFF]), Err(_)));
    }

    #[test]
    fn agent_should_reject_a_truncated_subtree_length() {
        assert!(matches!(Agent::from_bytes(&[1, 0, 0]), Err(_)));
    }

    #[test]
    fn agent_should_reject_a_subtree_length_past_the_buffer() {
        assert!(matches!(Agent::from_bytes(&[1, 0, 0, 0, 5, 0]), Err(_)));
    }

    #[test]
    fn agent_should_reject_an_empty_buffer() {
        assert!(matches!(Agent::from_bytes(&[]), Err(_)));
    }

    // --- AgentResolving round-trips ---

    fn resolving(pairs: &[(&str, &str)]) -> AgentResolving {
        let mut bindings = Bindings::new();
        for (k, v) in pairs {
            bindings.insert((*k).into(), (*v).into());
        }
        AgentResolving::new(bindings)
    }

    #[test]
    fn agent_resolving_should_round_trip_an_empty_resolving() {
        let res = resolving(&[]);
        let bytes = res.to_bytes();
        assert_eq!(AgentResolving::from_bytes(&bytes), Ok(res));
    }

    #[test]
    fn agent_resolving_should_round_trip_bindings() {
        let res = resolving(&[("c", "namur"), ("t", "20")]);
        let bytes = res.to_bytes();
        assert_eq!(AgentResolving::from_bytes(&bytes), Ok(res));
    }

    #[test]
    fn agent_resolving_should_reject_a_truncated_count() {
        assert!(matches!(AgentResolving::from_bytes(&[0]), Err(_)));
    }

    #[test]
    fn agent_resolving_should_reject_a_truncated_pair() {
        // count 1, but no key/value bytes follow.
        assert!(matches!(AgentResolving::from_bytes(&[0, 1]), Err(_)));
    }

    // --- CoordinationError round-trips ---

    fn error_roundtrip(error: CoordinationError) {
        let bytes = error.to_bytes();
        assert_eq!(CoordinationError::from_bytes(&bytes), Ok(error));
    }

    #[test]
    fn coordination_error_should_round_trip_every_variant() {
        error_roundtrip(CoordinationError::ActionFailed("queue".into()));
        error_roundtrip(CoordinationError::InvalidMedia("bad".into()));
        error_roundtrip(CoordinationError::OpenTerm("f(?x)".into()));
        error_roundtrip(CoordinationError::Conflict("?x".into()));
        error_roundtrip(CoordinationError::UnboundLocation("?bb".into()));
        error_roundtrip(CoordinationError::Timeout("ask(x)".into()));
        error_roundtrip(CoordinationError::UnboundTime("?d".into()));
        error_roundtrip(CoordinationError::UnspecifiedError("boom".into()));
    }

    #[test]
    fn coordination_error_should_round_trip_an_empty_message() {
        error_roundtrip(CoordinationError::ActionFailed(String::new()));
    }

    #[test]
    fn coordination_error_should_reject_an_unknown_tag() {
        // tag 9, then a well-formed empty message.
        assert!(matches!(CoordinationError::from_bytes(&[9, 0, 0]), Err(_)));
    }

    #[test]
    fn coordination_error_should_reject_an_empty_buffer() {
        assert!(matches!(CoordinationError::from_bytes(&[]), Err(_)));
    }

    // --- Reply round-trips ---

    fn reply_roundtrip(reply: Reply) {
        let bytes = reply.to_bytes();
        assert_eq!(Reply::from_bytes(&bytes), Ok(reply));
    }

    #[test]
    fn reply_should_round_trip_a_resolving() {
        reply_roundtrip(Reply::Resolved(resolving(&[("c", "namur")])));
    }

    #[test]
    fn reply_should_round_trip_an_empty_resolving() {
        reply_roundtrip(Reply::Resolved(resolving(&[])));
    }

    #[test]
    fn reply_should_round_trip_a_failure() {
        reply_roundtrip(Reply::Failed(CoordinationError::Timeout("ask(x)".into())));
    }

    #[test]
    fn reply_should_round_trip_a_malformed_request() {
        reply_roundtrip(Reply::Malformed("invalid action tag".into()));
    }

    #[test]
    fn reply_should_reject_an_unknown_tag() {
        assert!(matches!(Reply::from_bytes(&[7]), Err(_)));
    }

    #[test]
    fn reply_should_reject_an_empty_buffer() {
        assert!(matches!(Reply::from_bytes(&[]), Err(_)));
    }
}
