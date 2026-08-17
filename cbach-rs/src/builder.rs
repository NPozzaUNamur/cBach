//! # Agent builder
//!
//! Ergonomic, programmatic construction of a
//! [`cbach_core::model::agent::Agent`] over flat [`Term`]s. Terms are built with
//! [`atom`] (the arity-0 bare atom) and [`compound`] (a functor over [`Leaf`]
//! fields, themselves built with [`field`] and [`var`]); primitives
//! ([`tell`]/[`ask`]/[`nask`]/[`get`]) and operators ([`seq`]/[`par`]/[`choice`],
//! or the fluent [`AgentExt`]) build the agent.
//!
//! ## Example
//!
//! ```rust
//! use cbach_rs::builder::{tell, ask, compound, field, var, AgentExt};
//!
//! // tell(person(Namur, 30)) ; ask(person(?n, 30))
//! let agent = tell(compound("person", vec![field("Namur"), field("30")]))
//!     .seq(ask(compound("person", vec![var("n"), field("30")])));
//! # let _ = agent;
//! ```

use cbach_core::model::{action::Action, agent::Agent, term::{Leaf, Term}, time::TimeSpec};

/// A bare atom — the arity-0 tuple `name/0` (the old token).
pub fn atom(name: impl Into<Box<str>>) -> Term {
    Term::atom(name)
}

/// A tuple `functor(fields…)`.
pub fn compound(functor: impl Into<Box<str>>, args: Vec<Leaf>) -> Term {
    Term::new(functor, args)
}

/// An atom **field** (used inside [`compound`]).
pub fn field(name: impl Into<Box<str>>) -> Leaf {
    Leaf::atom(name)
}

/// A variable **field** `?name` (used inside [`compound`]).
pub fn var(name: impl Into<Box<str>>) -> Leaf {
    Leaf::var(name)
}

/// A `tell` primitive over a term (a bare string is an atom).
pub fn tell(term: impl Into<Term>) -> Agent {
    Agent::Primitive(Action::tell(term.into()))
}

/// An `ask` primitive over a term.
pub fn ask(term: impl Into<Term>) -> Agent {
    Agent::Primitive(Action::ask(term.into()))
}

/// A `nask` primitive over a term.
pub fn nask(term: impl Into<Term>) -> Agent {
    Agent::Primitive(Action::nask(term.into()))
}

/// A `get` primitive over a term.
pub fn get(term: impl Into<Term>) -> Agent {
    Agent::Primitive(Action::get(term.into()))
}

/// The blackboard a located primitive targets: an id, or a variable bound by an
/// earlier primitive (`bb("zone_a")`, `var("bb")`).
pub fn bb(name: impl Into<Box<str>>) -> Leaf {
    Leaf::atom(name)
}

/// A `tell` on the blackboard named by `location` — `tell(term)@location`.
pub fn tell_at(term: impl Into<Term>, location: Leaf) -> Agent {
    Agent::Primitive(Action::tell_at(term.into(), location))
}

/// An `ask` on the blackboard named by `location`.
pub fn ask_at(term: impl Into<Term>, location: Leaf) -> Agent {
    Agent::Primitive(Action::ask_at(term.into(), location))
}

/// A `nask` on the blackboard named by `location`.
pub fn nask_at(term: impl Into<Term>, location: Leaf) -> Agent {
    Agent::Primitive(Action::nask_at(term.into(), location))
}

/// A `get` on the blackboard named by `location`.
pub fn get_at(term: impl Into<Term>, location: Leaf) -> Agent {
    Agent::Primitive(Action::get_at(term.into(), location))
}

/// A time value of `n` seconds.
pub fn secs(n: u64) -> TimeSpec {
    TimeSpec::millis(n.saturating_mul(1_000))
}

/// A time value of `n` milliseconds.
pub fn millis(n: u64) -> TimeSpec {
    TimeSpec::millis(n)
}

/// A `tell` whose medium lives for `lifetime` — `tell{lifetime}(term)`.
pub fn tell_for(term: impl Into<Term>, lifetime: TimeSpec) -> Agent {
    Agent::Primitive(Action::tell(term.into()).timed(lifetime))
}

/// An `ask` that fails if still suspended after `timeout` — `ask{timeout}(term)`.
pub fn ask_within(term: impl Into<Term>, timeout: TimeSpec) -> Agent {
    Agent::Primitive(Action::ask(term.into()).timed(timeout))
}

/// A `nask` that fails if still suspended after `timeout`.
pub fn nask_within(term: impl Into<Term>, timeout: TimeSpec) -> Agent {
    Agent::Primitive(Action::nask(term.into()).timed(timeout))
}

/// A `get` that fails if still suspended after `timeout`.
pub fn get_within(term: impl Into<Term>, timeout: TimeSpec) -> Agent {
    Agent::Primitive(Action::get(term.into()).timed(timeout))
}

/// A `wait(d)` time agent — suspend for `duration`, then succeed.
pub fn wait(duration: TimeSpec) -> Agent {
    Agent::Wait(duration)
}

/// A `tell` of `count` occurrences — `tell(term[count])`.
pub fn tell_n(term: impl Into<Term>, count: u32) -> Agent {
    Agent::Primitive(Action::tell(term.into()).dense(count))
}

/// An `ask` for `count` matching occurrences — `ask(term[count])`.
pub fn ask_n(term: impl Into<Term>, count: u32) -> Agent {
    Agent::Primitive(Action::ask(term.into()).dense(count))
}

/// A `nask` succeeding while fewer than `count` occurrences are present.
pub fn nask_n(term: impl Into<Term>, count: u32) -> Agent {
    Agent::Primitive(Action::nask(term.into()).dense(count))
}

/// A `get` of `count` matching occurrences, consumed atomically.
pub fn get_n(term: impl Into<Term>, count: u32) -> Agent {
    Agent::Primitive(Action::get(term.into()).dense(count))
}

/// Sequence `left ; right`.
pub fn seq(left: Agent, right: Agent) -> Agent {
    Agent::Seq(Box::new(left), Box::new(right))
}

/// Parallel `left || right`.
pub fn par(left: Agent, right: Agent) -> Agent {
    Agent::Par(Box::new(left), Box::new(right))
}

/// Choice `left + right`.
pub fn choice(left: Agent, right: Agent) -> Agent {
    Agent::Choice(Box::new(left), Box::new(right))
}

/// Fluent composition over an [`Agent`].
pub trait AgentExt {
    /// Sequence `self ; other`.
    fn seq(self, other: Agent) -> Agent;
    /// Parallel `self || other`.
    fn par(self, other: Agent) -> Agent;
    /// Choice `self + other`.
    fn choice(self, other: Agent) -> Agent;
}

impl AgentExt for Agent {
    fn seq(self, other: Agent) -> Agent {
        seq(self, other)
    }
    fn par(self, other: Agent) -> Agent {
        par(self, other)
    }
    fn choice(self, other: Agent) -> Agent {
        choice(self, other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atom_should_build_an_arity_zero_term() {
        assert_eq!(atom("a"), Term::atom("a"));
    }

    #[test]
    fn compound_should_build_a_tuple_over_fields() {
        assert_eq!(
            compound("f", vec![field("a"), var("x")]),
            Term::new("f", vec![Leaf::atom("a"), Leaf::var("x")])
        );
    }

    #[test]
    fn primitives_should_accept_a_bare_string_as_an_atom() {
        assert_eq!(tell("t"), Agent::Primitive(Action::tell(Term::atom("t"))));
        assert_eq!(ask("t"), Agent::Primitive(Action::ask(Term::atom("t"))));
        assert_eq!(nask("t"), Agent::Primitive(Action::nask(Term::atom("t"))));
        assert_eq!(get("t"), Agent::Primitive(Action::get(Term::atom("t"))));
    }

    #[test]
    fn located_primitives_should_carry_their_blackboard() {
        assert_eq!(
            tell_at("t", bb("zone_a")),
            Agent::Primitive(Action::tell_at(Term::atom("t"), Leaf::atom("zone_a")))
        );
        assert_eq!(
            ask_at("t", bb("zone_a")),
            Agent::Primitive(Action::ask_at(Term::atom("t"), Leaf::atom("zone_a")))
        );
        assert_eq!(
            nask_at("t", bb("zone_a")),
            Agent::Primitive(Action::nask_at(Term::atom("t"), Leaf::atom("zone_a")))
        );
        assert_eq!(
            get_at("t", var("bb")),
            Agent::Primitive(Action::get_at(Term::atom("t"), Leaf::var("bb")))
        );
    }

    #[test]
    fn unlocated_primitives_should_target_the_default_blackboard() {
        assert_eq!(
            tell("t"),
            Agent::Primitive(Action {
                primitive: cbach_core::model::action::Primitive::Tell,
                media: Term::atom("t"),
                location: None,
                timing: None,
                multiplicity: 1,
            })
        );
    }

    #[test]
    fn timed_primitives_should_carry_their_time_budget() {
        assert_eq!(
            tell_for("t", secs(5)),
            Agent::Primitive(Action::tell(Term::atom("t")).timed(TimeSpec::millis(5_000)))
        );
        assert_eq!(
            ask_within("t", millis(200)),
            Agent::Primitive(Action::ask(Term::atom("t")).timed(TimeSpec::millis(200)))
        );
        assert_eq!(
            get_within("t", secs(1)),
            Agent::Primitive(Action::get(Term::atom("t")).timed(TimeSpec::millis(1_000)))
        );
        assert_eq!(
            nask_within("t", millis(50)),
            Agent::Primitive(Action::nask(Term::atom("t")).timed(TimeSpec::millis(50)))
        );
    }

    #[test]
    fn wait_should_build_a_wait_agent() {
        assert_eq!(wait(secs(3)), Agent::Wait(TimeSpec::millis(3_000)));
    }

    #[test]
    fn dense_primitives_should_carry_their_multiplicity() {
        assert_eq!(tell_n("t", 3), Agent::Primitive(Action::tell(Term::atom("t")).dense(3)));
        assert_eq!(ask_n("t", 2), Agent::Primitive(Action::ask(Term::atom("t")).dense(2)));
        assert_eq!(nask_n("t", 4), Agent::Primitive(Action::nask(Term::atom("t")).dense(4)));
        assert_eq!(get_n("t", 5), Agent::Primitive(Action::get(Term::atom("t")).dense(5)));
    }

    #[test]
    fn primitives_should_accept_a_compound_term() {
        assert_eq!(
            tell(compound("f", vec![field("a"), var("x")])),
            Agent::Primitive(Action::tell(Term::new(
                "f",
                vec![Leaf::atom("a"), Leaf::var("x")]
            )))
        );
    }

    #[test]
    fn free_operators_should_nest_agents() {
        assert_eq!(
            seq(tell("a"), ask("b")),
            Agent::Seq(
                Box::new(Agent::Primitive(Action::tell(Term::atom("a")))),
                Box::new(Agent::Primitive(Action::ask(Term::atom("b")))),
            )
        );
        assert!(matches!(par(tell("a"), tell("b")), Agent::Par(_, _)));
        assert!(matches!(choice(tell("a"), tell("b")), Agent::Choice(_, _)));
    }

    #[test]
    fn agent_ext_should_compose_fluently() {
        let agent = tell("x").seq(ask("y").par(get("z")));
        assert!(matches!(agent, Agent::Seq(_, _)));
    }

    #[test]
    fn agent_ext_choice_should_build_a_choice_node() {
        assert!(matches!(tell("a").choice(tell("b")), Agent::Choice(_, _)));
    }
}
