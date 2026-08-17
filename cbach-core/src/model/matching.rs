use std::collections::HashMap;

use super::term::{Leaf, Term};

// Map variable with value resolved in the blackboard
pub type Bindings = HashMap<Box<str>, Box<str>>;

pub fn match_into(template: &Term, ground: &Term, bindings: &mut Bindings) -> bool {
    template.functor == ground.functor && match_args_into(&template.args, &ground.args, bindings)
}

pub fn match_args_into(template: &[Leaf], ground: &[Leaf], bindings: &mut Bindings) -> bool {
    template.len() == ground.len() && template.iter().zip(ground).all(|(t, g)| match_leaf(t, g, bindings))
}

fn match_leaf(template: &Leaf, ground: &Leaf, bindings: &mut Bindings) -> bool {
    let Leaf::Atom(value) = ground else {
        return false;
    };
    match template {
        Leaf::Atom(name) => name == value,
        Leaf::Var(name) => match bindings.get(name) {
            // A repeated variable must bind consistently.
            Some(bound) => bound == value,
            None => {
                bindings.insert(name.clone(), value.clone());
                true
            }
        },
    }
}

// Allow to match a template to a ground real term
pub fn matches(template: &Term, ground: &Term) -> Option<Bindings> {
    let mut bindings = Bindings::new();
    if match_into(template, ground, &mut bindings) {
        Some(bindings)
    } else {
        None
    }
}

pub fn apply_leaf(leaf: &Leaf, bindings: &Bindings) -> Leaf {
    match leaf {
        Leaf::Var(name) => match bindings.get(name) {
            Some(value) => Leaf::Atom(value.clone()),
            None => leaf.clone(),
        },
        Leaf::Atom(_) => leaf.clone(),
    }
}


pub fn apply(template: &Term, bindings: &Bindings) -> Term {
    let args = template.args.iter().map(|leaf| apply_leaf(leaf, bindings)).collect();
    Term { functor: template.functor.clone(), args }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_should_bind_a_variable() {
        let template = Term::new("f", vec![Leaf::var("x")]);
        let ground = Term::new("f", vec![Leaf::atom("a")]);
        assert_eq!(matches(&template, &ground).unwrap().get("x").map(AsRef::as_ref), Some("a"));
    }

    #[test]
    fn matches_should_succeed_on_equal_atoms() {
        assert!(matches(&Term::atom("a"), &Term::atom("a")).is_some());
    }

    #[test]
    fn matches_should_fail_on_different_atoms() {
        assert!(matches(&Term::atom("a"), &Term::atom("b")).is_none());
    }

    #[test]
    fn matches_should_fail_on_different_functors() {
        let template = Term::new("f", vec![Leaf::var("x")]);
        let ground = Term::new("g", vec![Leaf::atom("a")]);
        assert!(matches(&template, &ground).is_none());
    }

    #[test]
    fn matches_should_fail_on_different_arities() {
        let template = Term::new("f", vec![Leaf::var("x")]);
        let ground = Term::new("f", vec![Leaf::atom("a"), Leaf::atom("b")]);
        assert!(matches(&template, &ground).is_none());
    }

    #[test]
    fn matches_should_bind_several_variables() {
        let template = Term::new("heat", vec![Leaf::var("city"), Leaf::var("t")]);
        let ground = Term::new("heat", vec![Leaf::atom("namur"), Leaf::atom("20")]);
        let bindings = matches(&template, &ground).unwrap();
        assert_eq!(bindings.get("city").map(AsRef::as_ref), Some("namur"));
        assert_eq!(bindings.get("t").map(AsRef::as_ref), Some("20"));
    }

    #[test]
    fn apply_should_substitute_bound_variables() {
        let mut bindings = Bindings::new();
        bindings.insert("city".into(), "namur".into());
        // heat(?city, ?t) with {city -> namur} becomes heat(namur, ?t)
        let template = Term::new("heat", vec![Leaf::var("city"), Leaf::var("t")]);
        assert_eq!(
            apply(&template, &bindings),
            Term::new("heat", vec![Leaf::atom("namur"), Leaf::var("t")])
        );
    }

    #[test]
    fn matches_should_enforce_repeated_variable_consistency() {
        let template = Term::new("p", vec![Leaf::var("x"), Leaf::var("x")]);
        let same = Term::new("p", vec![Leaf::atom("a"), Leaf::atom("a")]);
        let different = Term::new("p", vec![Leaf::atom("a"), Leaf::atom("b")]);
        assert!(matches(&template, &same).is_some());
        assert!(matches(&template, &different).is_none());
    }
}
