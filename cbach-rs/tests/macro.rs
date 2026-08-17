//! Tests of the `bach!` macro term syntax (exercised through `cbach-rs`).

use cbach_core::model::{action::Action, agent::Agent, term::{Leaf, Term}};
use cbach_rs::bach;

#[test]
fn bach_should_build_an_atom_primitive() {
    assert_eq!(bach!(tell(hello)), Agent::Primitive(Action::tell(Term::atom("hello"))));
}

#[test]
fn bach_should_build_a_compound_term() {
    assert_eq!(
        bach!(tell(person(Namur, 30))),
        Agent::Primitive(Action::tell(Term::new(
            "person",
            vec![Leaf::atom("Namur"), Leaf::atom("30")]
        )))
    );
}

#[test]
fn bach_should_build_a_variable_field() {
    assert_eq!(
        bach!(ask(parent(?x, bob))),
        Agent::Primitive(Action::ask(Term::new(
            "parent",
            vec![Leaf::var("x"), Leaf::atom("bob")]
        )))
    );
}

#[test]
fn bach_should_splice_a_rust_value_with_var() {
    let t = "30";
    assert_eq!(
        bach!(tell(temp(var t, london))),
        Agent::Primitive(Action::tell(Term::new(
            "temp",
            vec![Leaf::atom("30"), Leaf::atom("london")]
        )))
    );
}

#[test]
fn bach_should_splice_a_top_level_value_as_an_atom() {
    let topic = "weather";
    assert_eq!(bach!(tell(var topic)), Agent::Primitive(Action::tell(Term::atom("weather"))));
}

#[test]
fn bach_should_respect_operator_precedence() {
    // tell(a) ; tell(b) || tell(c)  ->  Par(Seq(a, b), c)
    assert!(matches!(bach!(tell(a) ; tell(b) || tell(c)), Agent::Par(_, _)));
}
