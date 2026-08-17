use std::fmt;

/// Field of a SI-Term or template
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Leaf {
    Atom(Box<str>),
    Var(Box<str>),
}

impl Leaf {
    /// A ground atom field.
    pub fn atom(name: impl Into<Box<str>>) -> Self {
        Leaf::Atom(name.into())
    }

    /// A variable field `?name`.
    pub fn var(name: impl Into<Box<str>>) -> Self {
        Leaf::Var(name.into())
    }

    /// `true` if this field is ground (an atom).
    pub fn is_closed(&self) -> bool {
        matches!(self, Leaf::Atom(_))
    }
}

impl fmt::Display for Leaf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Leaf::Atom(name) => write!(f, "{name}"),
            Leaf::Var(name) => write!(f, "?{name}"),
        }
    }
}

/// Takes the form of a functor(arg, arg, atg)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Term {
    pub functor: Box<str>,
    pub args: Vec<Leaf>,
}

impl Term {
    
    pub fn new(functor: impl Into<Box<str>>, args: Vec<Leaf>) -> Self {
        Term { functor: functor.into(), args }
    }

    /// A token like term
    pub fn atom(name: impl Into<Box<str>>) -> Self {
        Term { functor: name.into(), args: Vec::new() }
    }

    pub fn functor(&self) -> &str {
        &self.functor
    }

    pub fn arity(&self) -> usize {
        self.args.len()
    }

    /// Check if it is a tempalte
    pub fn is_closed(&self) -> bool {
        self.args.iter().all(Leaf::is_closed)
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.functor)?;
        if !self.args.is_empty() {
            write!(f, "(")?;
            for (i, arg) in self.args.iter().enumerate() {
                if i > 0 {
                    write!(f, ",")?;
                }
                write!(f, "{arg}")?;
            }
            write!(f, ")")?;
        }
        Ok(())
    }
}

// Cast String into term
impl From<&str> for Term {
    fn from(name: &str) -> Self {
        Term::atom(name)
    }
}
impl From<String> for Term {
    fn from(name: String) -> Self {
        Term::atom(name)
    }
}
impl From<Box<str>> for Term {
    fn from(name: Box<str>) -> Self {
        Term::atom(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atom_should_be_a_closed_arity_zero_term() {
        let atom = Term::atom("Namur");
        assert_eq!(atom.functor(), "Namur");
        assert_eq!(atom.arity(), 0);
        assert!(atom.is_closed());
    }

    #[test]
    fn new_should_expose_functor_and_arity() {
        let term = Term::new("f", vec![Leaf::atom("a"), Leaf::atom("b")]);
        assert_eq!(term.functor(), "f");
        assert_eq!(term.arity(), 2);
    }

    #[test]
    fn is_closed_should_detect_a_variable_field() {
        let term = Term::new("f", vec![Leaf::atom("a"), Leaf::var("x")]);
        assert!(!term.is_closed());
    }

    #[test]
    fn leaf_should_report_closedness() {
        assert!(Leaf::atom("a").is_closed());
        assert!(!Leaf::var("x").is_closed());
    }

    #[test]
    fn display_should_render_each_kind() {
        assert_eq!(Term::atom("Namur").to_string(), "Namur");
        assert_eq!(Leaf::var("x").to_string(), "?x");
        let term = Term::new("f", vec![Leaf::atom("a"), Leaf::var("y")]);
        assert_eq!(term.to_string(), "f(a,?y)");
    }

    #[test]
    fn from_conversions_should_build_arity_zero_atoms() {
        let from_str: Term = "a".into();
        let from_string: Term = String::from("a").into();
        let from_box: Term = Box::<str>::from("a").into();
        assert_eq!(from_str, Term::atom("a"));
        assert_eq!(from_string, Term::atom("a"));
        assert_eq!(from_box, Term::atom("a"));
    }
}
