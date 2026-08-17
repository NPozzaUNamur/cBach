use cbach_core::model::{
    action::Action, agent::Agent, agent_resolving::AgentResolving,
    coordination_error::CoordinationError, reply::Reply, term::{Leaf, Term},
};
use cbach_core::protocol::{
    frame::{frame, take_frame},
    from_bytes::FromBytes,
    to_bytes::ToBytes,
};
use bytes::BytesMut;
use proptest::prelude::*;

// A bounded name — any UTF-8 string short enough for the u16 length field.
fn name_strategy() -> impl Strategy<Value = String> {
    proptest::string::string_regex(".{0,16}").unwrap()
}

// A flat term: a functor and 0..=3 leaf fields (atoms or variables).
fn term_strategy() -> impl Strategy<Value = Term> {
    let leaf = prop_oneof![
        name_strategy().prop_map(Leaf::atom),
        name_strategy().prop_map(Leaf::var),
    ];
    (name_strategy(), proptest::collection::vec(leaf, 0..4))
        .prop_map(|(functor, args)| Term::new(functor, args))
}

fn action_strategy() -> impl Strategy<Value = Action> {
    (0u8..4, term_strategy()).prop_map(|(tag, term)| match tag {
        0 => Action::tell(term),
        1 => Action::ask(term),
        2 => Action::nask(term),
        _ => Action::get(term),
    })
}

// A bounded recursive agent tree: primitives at the leaves, operators inside.
fn agent_strategy() -> impl Strategy<Value = Agent> {
    let leaf = action_strategy().prop_map(Agent::Primitive);
    leaf.prop_recursive(6, 64, 2, |inner| {
        (0u8..3, inner.clone(), inner).prop_map(|(tag, left, right)| {
            let (left, right) = (Box::new(left), Box::new(right));
            match tag {
                0 => Agent::Seq(left, right),
                1 => Agent::Par(left, right),
                _ => Agent::Choice(left, right),
            }
        })
    })
}

// A bounded resolving: a bindings map of 0..=3 (var, value) pairs.
fn resolving_strategy() -> impl Strategy<Value = AgentResolving> {
    proptest::collection::hash_map(name_strategy(), name_strategy(), 0..4).prop_map(|map| {
        let bindings = map
            .into_iter()
            .map(|(k, v)| (k.into_boxed_str(), v.into_boxed_str()))
            .collect();
        AgentResolving::new(bindings)
    })
}

// A coordination error: any variant, carrying a bounded message.
fn error_strategy() -> impl Strategy<Value = CoordinationError> {
    (0u8..8, name_strategy()).prop_map(|(tag, message)| match tag {
        0 => CoordinationError::ActionFailed(message),
        1 => CoordinationError::InvalidMedia(message),
        2 => CoordinationError::OpenTerm(message),
        3 => CoordinationError::Conflict(message),
        4 => CoordinationError::UnboundLocation(message),
        5 => CoordinationError::Timeout(message),
        6 => CoordinationError::UnboundTime(message),
        _ => CoordinationError::UnspecifiedError(message),
    })
}

// A reply: any of the three envelope variants.
fn reply_strategy() -> impl Strategy<Value = Reply> {
    prop_oneof![
        resolving_strategy().prop_map(Reply::Resolved),
        error_strategy().prop_map(Reply::Failed),
        name_strategy().prop_map(|m| Reply::Malformed(m.into_boxed_str())),
    ]
}

proptest! {
    #[test]
    fn term_should_round_trip_through_the_protocol(term in term_strategy()) {
        let bytes = term.to_bytes();
        prop_assert_eq!(Term::from_bytes(&bytes), Ok(term));
    }

    #[test]
    fn agent_should_round_trip_through_the_protocol(agent in agent_strategy()) {
        let bytes = agent.to_bytes();
        prop_assert_eq!(Agent::from_bytes(&bytes), Ok(agent));
    }

    #[test]
    fn agent_resolving_should_round_trip_through_the_protocol(resolving in resolving_strategy()) {
        let bytes = resolving.to_bytes();
        prop_assert_eq!(AgentResolving::from_bytes(&bytes), Ok(resolving));
    }

    #[test]
    fn agent_decode_should_never_panic_on_arbitrary_bytes(
        bytes in proptest::collection::vec(any::<u8>(), 0..256)
    ) {
        // Must return Ok/Err — never panic.
        let _ = Agent::from_bytes(&bytes);
    }

    #[test]
    fn agent_resolving_decode_should_never_panic_on_arbitrary_bytes(
        bytes in proptest::collection::vec(any::<u8>(), 0..256)
    ) {
        let _ = AgentResolving::from_bytes(&bytes);
    }

    #[test]
    fn coordination_error_should_round_trip_through_the_protocol(error in error_strategy()) {
        let bytes = error.to_bytes();
        prop_assert_eq!(CoordinationError::from_bytes(&bytes), Ok(error));
    }

    #[test]
    fn reply_should_round_trip_through_the_protocol(reply in reply_strategy()) {
        let bytes = reply.to_bytes();
        prop_assert_eq!(Reply::from_bytes(&bytes), Ok(reply));
    }

    #[test]
    fn reply_decode_should_never_panic_on_arbitrary_bytes(
        bytes in proptest::collection::vec(any::<u8>(), 0..256)
    ) {
        let _ = Reply::from_bytes(&bytes);
    }

    #[test]
    fn a_framed_payload_should_survive_the_round_trip(
        payload in proptest::collection::vec(any::<u8>(), 0..512)
    ) {
        let mut buffer = BytesMut::from(&frame(&payload)[..]);
        let taken = take_frame(&mut buffer).unwrap();
        prop_assert_eq!(taken.as_deref(), Some(&payload[..]));
        prop_assert!(buffer.is_empty());
    }

    #[test]
    fn take_frame_should_never_panic_on_arbitrary_bytes(
        bytes in proptest::collection::vec(any::<u8>(), 0..256)
    ) {
        let mut buffer = BytesMut::from(&bytes[..]);
        let _ = take_frame(&mut buffer);
    }
}
