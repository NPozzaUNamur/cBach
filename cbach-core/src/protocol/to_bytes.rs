use crate::model::{
    action::{Action, Primitive},
    agent::Agent,
    agent_resolving::AgentResolving,
    coordination_error::CoordinationError,
    reply::Reply,
    term::{Leaf, Term},
    time::TimeSpec,
};

use bytes::{Bytes, BytesMut, BufMut};

pub trait ToBytes {

    /// Encode a structure into a bytes array
    ///
    /// ### Arguments
    /// - `&self`: A borrowed reference to the attached structure instance
    ///
    /// ### Result
    /// - `Bytes`: Byte arrays representing the structure instance
    fn to_bytes(&self) -> Bytes;
}

// Write a u16-length-prefixed UTF-8 string.
fn put_str(buf: &mut BytesMut, value: &str) {
    let bytes = value.as_bytes();
    buf.put_u16(bytes.len() as u16);
    buf.extend_from_slice(bytes);
}

// Encode a leaf field: `Atom` = tag 0 + name; `Var` = tag 1 + name.
fn encode_leaf(buf: &mut BytesMut, leaf: &Leaf) {
    match leaf {
        Leaf::Atom(name) => {
            buf.put_u8(0);
            put_str(buf, name);
        }
        Leaf::Var(name) => {
            buf.put_u8(1);
            put_str(buf, name);
        }
    }
}

// Encode a time value: `Duration` = tag 0 + u64 ms; `Var` = tag 1 + name.
fn encode_time(buf: &mut BytesMut, timing: &TimeSpec) {
    match timing {
        TimeSpec::Duration(ms) => {
            buf.put_u8(0);
            buf.put_u64(*ms);
        }
        TimeSpec::Var(name) => {
            buf.put_u8(1);
            put_str(buf, name);
        }
    }
}

fn encode_term(buf: &mut BytesMut, term: &Term) {
    put_str(buf, &term.functor);
    buf.put_u16(term.args.len() as u16);
    for leaf in &term.args {
        encode_leaf(buf, leaf);
    }
}

impl ToBytes for Term {
    fn to_bytes(&self) -> Bytes {
        let mut buf = BytesMut::new();
        encode_term(&mut buf, self);
        buf.freeze()
    }
}

impl ToBytes for Action {

    fn to_bytes(&self) -> Bytes {
        let mut buf = BytesMut::new();
        let tag = match self.primitive {
            Primitive::Tell => 0u8,
            Primitive::Ask => 1,
            Primitive::Nask => 2,
            Primitive::Get => 3,
        };
        buf.put_u8(tag);
        encode_term(&mut buf, &self.media);
        match &self.location {
            Some(location) => {
                buf.put_u8(1);
                encode_leaf(&mut buf, location);
            }
            None => buf.put_u8(0),
        }
        match &self.timing {
            Some(timing) => {
                buf.put_u8(1);
                encode_time(&mut buf, timing);
            }
            None => buf.put_u8(0),
        }
        buf.put_u32(self.multiplicity);
        buf.freeze()
    }
}

impl ToBytes for Agent {

    fn to_bytes(&self) -> Bytes {
        let mut buf = BytesMut::new();

        match self {
            // Primitive: node tag 0, then the leaf action's own encoding.
            Agent::Primitive(action) => {
                buf.put_u8(0);
                buf.extend_from_slice(&action.to_bytes());
            }
            Agent::Seq(left, right) => encode_agent_pair(&mut buf, 1, left, right),
            Agent::Par(left, right) => encode_agent_pair(&mut buf, 2, left, right),
            Agent::Choice(left, right) => encode_agent_pair(&mut buf, 3, left, right),
            Agent::Wait(timing) => {
                buf.put_u8(4);
                encode_time(&mut buf, timing);
            }
        }

        buf.freeze()
    }
}

// Write `tag`, the u32-length-prefixed `left` subtree, then the `right` subtree.
fn encode_agent_pair(buf: &mut BytesMut, tag: u8, left: &Agent, right: &Agent) {
    buf.put_u8(tag);
    let left_bytes = left.to_bytes();
    buf.put_u32(left_bytes.len() as u32);
    buf.extend_from_slice(&left_bytes);
    buf.extend_from_slice(&right.to_bytes());
}

impl ToBytes for AgentResolving {

    fn to_bytes(&self) -> Bytes {
        let mut buf = BytesMut::new();
        buf.put_u16(self.bindings.len() as u16);
        let mut entries: Vec<_> = self.bindings.iter().collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        for (var, value) in entries {
            put_str(&mut buf, var);
            put_str(&mut buf, value);
        }
        buf.freeze()
    }
}

impl ToBytes for CoordinationError {

    fn to_bytes(&self) -> Bytes {
        let (tag, message) = match self {
            CoordinationError::ActionFailed(message) => (0u8, message),
            CoordinationError::InvalidMedia(message) => (1, message),
            CoordinationError::OpenTerm(message) => (2, message),
            CoordinationError::Conflict(message) => (3, message),
            CoordinationError::UnboundLocation(message) => (4, message),
            CoordinationError::Timeout(message) => (5, message),
            CoordinationError::UnboundTime(message) => (6, message),
            CoordinationError::UnspecifiedError(message) => (7, message),
        };
        let mut buf = BytesMut::new();
        buf.put_u8(tag);
        put_str(&mut buf, message);
        buf.freeze()
    }
}

impl ToBytes for Reply {

    fn to_bytes(&self) -> Bytes {
        let mut buf = BytesMut::new();
        match self {
            Reply::Resolved(resolving) => {
                buf.put_u8(0);
                buf.extend_from_slice(&resolving.to_bytes());
            }
            Reply::Failed(error) => {
                buf.put_u8(1);
                buf.extend_from_slice(&error.to_bytes());
            }
            Reply::Malformed(message) => {
                buf.put_u8(2);
                put_str(&mut buf, message);
            }
        }
        buf.freeze()
    }
}
