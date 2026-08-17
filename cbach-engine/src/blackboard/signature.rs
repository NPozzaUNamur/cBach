use crate::model::media::Media;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Signature {
    functor: Box<str>,
    arity: usize,
}

impl Signature {

    pub fn of(term: &Media) -> Self {
        Self { functor: term.functor.clone(), arity: term.args.len() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::media::Media;
    use cbach_core::model::term::Leaf;

    #[test]
    fn structured_terms_with_the_same_functor_and_arity_share_a_signature() {
        let a = Media::new("f", vec![Leaf::atom("a")]);
        let b = Media::new("f", vec![Leaf::atom("b")]);
        assert_eq!(Signature::of(&a), Signature::of(&b));
    }

    #[test]
    fn different_functors_yield_different_signatures() {
        let f = Media::new("f", vec![Leaf::atom("a")]);
        let g = Media::new("g", vec![Leaf::atom("a")]);
        assert_ne!(Signature::of(&f), Signature::of(&g));
    }

    #[test]
    fn different_arities_yield_different_signatures() {
        let unary = Media::new("f", vec![Leaf::atom("a")]);
        let binary = Media::new("f", vec![Leaf::atom("a"), Leaf::atom("b")]);
        assert_ne!(Signature::of(&unary), Signature::of(&binary));
    }

    #[test]
    fn an_atom_routes_on_its_own_name_at_arity_zero() {
        assert_eq!(Signature::of(&Media::atom("alice")), Signature::of(&Media::atom("alice")));
        assert_ne!(Signature::of(&Media::atom("alice")), Signature::of(&Media::atom("bob")));
        // An atom and a unary structured term of the same name differ (arity).
        assert_ne!(
            Signature::of(&Media::atom("f")),
            Signature::of(&Media::new("f", vec![Leaf::atom("a")]))
        );
    }
}
