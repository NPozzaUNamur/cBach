use std::fmt;

use super::action::Action;
use super::time::TimeSpec;

#[derive(Debug, PartialEq, Clone)]
pub enum Agent {
    Primitive(Action),
    Wait(TimeSpec), // Wait until a time
    Seq(Box<Agent>, Box<Agent>),
    Par(Box<Agent>, Box<Agent>),
    Choice(Box<Agent>, Box<Agent>),
}

impl Agent {

    fn fmt_operand(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Agent::Seq(_, _) | Agent::Par(_, _) | Agent::Choice(_, _) => write!(f, "({self})"),
            _ => write!(f, "{self}"),
        }
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (left, operator, right) = match self {
            Agent::Primitive(action) => return write!(f, "{action}"),
            Agent::Wait(duration) => return write!(f, "wait({duration})"),
            Agent::Seq(left, right) => (left, ";", right),
            Agent::Par(left, right) => (left, "||", right),
            Agent::Choice(left, right) => (left, "+", right),
        };
        left.fmt_operand(f)?;
        write!(f, " {operator} ")?;
        right.fmt_operand(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::term::Leaf;

    fn tell(name: &str) -> Agent {
        Agent::Primitive(Action::tell(name.into()))
    }

    #[test]
    fn display_should_render_a_primitive_as_its_action() {
        assert_eq!(tell("a").to_string(), "tell(a)");
        assert_eq!(
            Agent::Primitive(Action::get_at("t".into(), Leaf::atom("zone_a"))).to_string(),
            "get(t)@zone_a"
        );
    }

    #[test]
    fn display_should_render_a_wait_agent() {
        assert_eq!(Agent::Wait(TimeSpec::millis(5_000)).to_string(), "wait(5000ms)");
    }

    #[test]
    fn display_should_render_each_operator() {
        let seq = Agent::Seq(Box::new(tell("a")), Box::new(tell("b")));
        let par = Agent::Par(Box::new(tell("a")), Box::new(tell("b")));
        let choice = Agent::Choice(Box::new(tell("a")), Box::new(tell("b")));

        assert_eq!(seq.to_string(), "tell(a) ; tell(b)");
        assert_eq!(par.to_string(), "tell(a) || tell(b)");
        assert_eq!(choice.to_string(), "tell(a) + tell(b)");
    }

    #[test]
    fn display_should_parenthesise_a_composed_operand() {
        // Par(Seq(a, b), c) — the parentheses are what keep this unambiguous.
        let agent = Agent::Par(
            Box::new(Agent::Seq(Box::new(tell("a")), Box::new(tell("b")))),
            Box::new(tell("c")),
        );
        assert_eq!(agent.to_string(), "(tell(a) ; tell(b)) || tell(c)");

        // …and on the right-hand side too.
        let agent = Agent::Seq(
            Box::new(tell("a")),
            Box::new(Agent::Choice(Box::new(tell("b")), Box::new(tell("c")))),
        );
        assert_eq!(agent.to_string(), "tell(a) ; (tell(b) + tell(c))");
    }

    #[test]
    fn display_should_not_parenthesise_a_leaf_operand() {
        let agent = Agent::Seq(Box::new(tell("a")), Box::new(Agent::Wait(TimeSpec::millis(1))));
        assert_eq!(agent.to_string(), "tell(a) ; wait(1ms)");
    }
}
