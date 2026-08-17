//! # Directive
//!
//! The protocol by which a job is installed, confirmed and cancelled — expressed
//! entirely in tuples, so a requester needs nothing but the four primitives.
//!
//! ```text
//! tell(new(job7, hr_in, "hr(?p,?v)", outbox, "mean(?p,?v)", mean, v, 600))@control
//!      │      │       │              │       │              │     │  │
//!      │      │       │              │       │              │     │  └ window, whole seconds
//!      │      │       │              │       │              │     └ the aggregated variable
//!      │      │       │              │       │              └ the reduction
//!      │      │       │              │       └ the shape emitted
//!      │      │       │              └ blackboard written to
//!      │      │       └ template matched (every other variable groups)
//!      │      └ blackboard drained
//!      └ identifier, chosen by the requester
//! ```
//!
//! Then `added(job7)` comes back, `ask(added(job7))` confirms, and
//! `get(added(job7))` cancels.
//!
//! ## Three things that surprise people
//!
//! - **The aggregated variable is written bare** (`v`, not `?v`). A `?v` field
//!   would make the `new/8` term *open*, and the service rejects an open `tell`
//!   outright — the requester's own `tell` would fail with
//!   `CoordinationError::OpenTerm` before the aggregator ever saw it. Failing
//!   early and locally is the right behaviour, but it is not obvious.
//! - **Patterns must contain no spaces.** The term grammar is whitespace
//!   sensitive: `hr(?p,?v)` parses, `hr(?p, ?v)` does not.
//! - **`_` is not a wildcard in cBach**, it is an ordinary atom. As a
//!   convenience this module rewrites a standalone `_` field into a freshly
//!   numbered variable before parsing, so `hr(_,?v)` means what it looks like and
//!   two `_` fields stay independent. The rewriting is textual and needs no
//!   change to the model or the grammar.
//!
//! ## Example
//!
//! ```rust
//! use cbach_aggregator::model::directive::Directive;
//!
//! // The template the aggregator parks on.
//! assert_eq!(Directive::template().arity(), 8);
//! ```

use std::collections::HashSet;
use std::time::Duration;

use cbach_core::model::{
    agent_resolving::AgentResolving,
    term::{Leaf, Term},
};
use cbach_rs::lang::parse_term;

use super::operation::{Operation, SUPPORTED};

/// Functor of a directive.
pub const NEW: &str = "new";
/// Functor of the acknowledgement, which doubles as the cancellation handle.
pub const ADDED: &str = "added";
/// Functor of a refusal.
pub const REJECTED: &str = "rejected";

/// The variable names of [`Directive::template`], in field order.
const FIELDS: [&str; 8] = [
    "id",
    "origin",
    "origin_pattern",
    "target",
    "target_pattern",
    "operation",
    "agg",
    "window",
];

/// A validated aggregate-and-flush job.
///
/// ## Example
///
/// ```rust
/// use cbach_aggregator::model::directive::Directive;
/// use cbach_core::model::{agent_resolving::AgentResolving, matching::Bindings};
///
/// let mut bindings = Bindings::new();
/// for (var, value) in [
///     ("id", "job7"), ("origin", "hr_in"), ("origin_pattern", "hr(?p,?v)"),
///     ("target", "outbox"), ("target_pattern", "mean(?p,?v)"),
///     ("operation", "mean"), ("agg", "v"), ("window", "600"),
/// ] {
///     bindings.insert(var.into(), value.into());
/// }
///
/// let directive = Directive::from_bindings(&AgentResolving::new(bindings)).unwrap();
/// assert_eq!(directive.group_vars(), vec!["p".to_string().into_boxed_str()]);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Directive {
    /// The requester's identifier for this job.
    pub id: Box<str>,
    /// The blackboard samples are consumed from.
    pub origin: Leaf,
    /// The template matched against each sample.
    pub origin_pattern: Term,
    /// The blackboard aggregates are told to.
    pub target: Leaf,
    /// The shape each aggregate takes.
    pub target_pattern: Term,
    /// How a window is reduced.
    pub operation: Operation,
    /// The variable holding the value being reduced.
    pub agg_var: Box<str>,
    /// The tumbling window's length.
    pub window: Duration,
}

/// A directive that will not be run, and the reason a requester is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    /// The identifier, when the directive carried a readable one.
    pub id: Option<Box<str>>,
    /// Why it was refused, in words a requester can act on.
    pub reason: String,
}

impl Rejection {
    // A refusal that can be addressed to its requester.
    fn of(id: &str, reason: impl Into<String>) -> Self {
        Self { id: Some(id.into()), reason: reason.into() }
    }
}

impl Directive {
    /// The all-variable `new/8` template the aggregator parks on.
    pub fn template() -> Term {
        Term::new(NEW, FIELDS.iter().map(|name| Leaf::var(*name)).collect())
    }

    /// Validate the bindings an accepted `new/8` returned.
    ///
    /// # Arguments
    ///
    /// - `resolving`: the bindings from `get(new(?id,…))`.
    ///
    /// # Errors
    ///
    /// A [`Rejection`] naming the field at fault. Every rule below exists to make
    /// one later failure impossible, so a directive that passes can always be run:
    /// in particular the emitted term is guaranteed **closed**, so the aggregate's
    /// `tell` can never fail with an open term.
    pub fn from_bindings(resolving: &AgentResolving) -> Result<Self, Rejection> {
        let field = |name: &str| -> Result<Box<str>, Rejection> {
            resolving.get(name).map(Box::<str>::from).ok_or(Rejection {
                id: resolving.get("id").map(Box::<str>::from),
                reason: format!("the directive did not bind {name}"),
            })
        };

        let id = field("id")?;
        let origin = field("origin")?;
        let target = field("target")?;
        let operation_name = field("operation")?;
        let agg_var = field("agg")?;
        let window_secs = field("window")?;

        let origin_pattern = parse_pattern(&id, "origin", &field("origin_pattern")?)?;
        let target_pattern = parse_pattern(&id, "target", &field("target_pattern")?)?;

        let operation = Operation::parse(&operation_name).ok_or_else(|| {
            let known: Vec<_> = SUPPORTED.iter().map(Operation::keyword).collect();
            Rejection::of(
                &id,
                format!("unknown operation {operation_name}; expected one of {}", known.join(", ")),
            )
        })?;

        let window = match window_secs.parse::<u64>() {
            Ok(0) | Err(_) => {
                return Err(Rejection::of(
                    &id,
                    format!("window {window_secs} is not a positive whole number of seconds"),
                ));
            }
            Ok(seconds) => Duration::from_secs(seconds),
        };

        let occurrences = vars_of(&origin_pattern).filter(|name| ***name == *agg_var).count();
        if occurrences == 0 {
            return Err(Rejection::of(
                &id,
                format!("?{agg_var} does not appear in the origin pattern {origin_pattern}"),
            ));
        }
        if occurrences > 1 {
            return Err(Rejection::of(
                &id,
                format!("?{agg_var} appears more than once in the origin pattern"),
            ));
        }

        // Every variable the target emits must be one the origin can bind, or the
        // aggregate would be an open term the service refuses.
        let bindable: HashSet<&str> = vars_of(&origin_pattern).map(|name| &**name).collect();
        if let Some(unbindable) = vars_of(&target_pattern).find(|name| !bindable.contains(&***name))
        {
            return Err(Rejection::of(
                &id,
                format!("the target pattern uses ?{unbindable}, which the origin cannot bind"),
            ));
        }

        // A job whose output matches its own input would consume what it emits.
        if origin == target
            && origin_pattern.functor() == target_pattern.functor()
            && origin_pattern.arity() == target_pattern.arity()
        {
            return Err(Rejection::of(
                &id,
                format!(
                    "the emitted {}/{} would be re-consumed by this job's own origin \
                     (this check is conservative: it refuses any same-signature pair \
                     on one blackboard)",
                    target_pattern.functor(),
                    target_pattern.arity()
                ),
            ));
        }

        Ok(Self {
            id,
            origin: Leaf::atom(origin),
            origin_pattern,
            target: Leaf::atom(target),
            target_pattern,
            operation,
            agg_var,
            window,
        })
    }

    /// The grouping variables: every origin variable but the aggregated one, in
    /// the order they appear.
    ///
    /// One aggregate is emitted per distinct combination of their values.
    pub fn group_vars(&self) -> Vec<Box<str>> {
        vars_of(&self.origin_pattern)
            .filter(|name| ***name != *self.agg_var)
            .cloned()
            .collect()
    }

    /// `added(ID)` — the acknowledgement, and the capability that cancels it.
    pub fn added(&self) -> Term {
        Term::new(ADDED, vec![Leaf::atom(self.id.clone())])
    }
}

/// `added(ID)` for an identifier that has no [`Directive`] to hand.
pub fn added(id: &str) -> Term {
    Term::new(ADDED, vec![Leaf::atom(id)])
}

/// `rejected(ID, "reason")` — the counterpart to `added`.
///
/// The reason travels as a quoted atom, so any `"` in it is replaced: a quoted
/// atom's body may contain anything except the delimiter, and there is no escape.
pub fn rejected(id: &str, reason: &str) -> Term {
    Term::new(
        REJECTED,
        vec![Leaf::atom(id), Leaf::atom(reason.replace('"', "'"))],
    )
}

// The variables of a term, in field order.
fn vars_of(term: &Term) -> impl Iterator<Item = &Box<str>> {
    term.args.iter().filter_map(|leaf| match leaf {
        Leaf::Var(name) => Some(name),
        Leaf::Atom(_) => None,
    })
}

// Expand `_` fields, then parse — reporting which of the two patterns failed.
fn parse_pattern(id: &str, which: &str, text: &str) -> Result<Term, Rejection> {
    parse_term(&expand_wildcards(text)).map_err(|_| {
        Rejection::of(
            id,
            format!(
                "the {which} pattern {text} is not a single term \
                 (variables are written ?name, and a pattern may contain no spaces)"
            ),
        )
    })
}

// Rewrite each standalone `_` field into a distinct fresh variable.
//
// cBach has no wildcard: `_` is an ordinary atom, and reusing one variable twice
// would instead demand that both fields be equal. Numbering keeps them
// independent. The scan is textual, which is safe because a pattern already
// travels inside a quoted atom and so cannot contain a nested quote.
fn expand_wildcards(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut field = String::new();
    let mut fresh = 0usize;

    let flush = |field: &mut String, out: &mut String, fresh: &mut usize| {
        if field == "_" {
            out.push_str(&format!("?__{fresh}"));
            *fresh += 1;
        } else {
            out.push_str(field);
        }
        field.clear();
    };

    for character in pattern.chars() {
        match character {
            '(' | ',' | ')' => {
                flush(&mut field, &mut out, &mut fresh);
                out.push(character);
            }
            _ => field.push(character),
        }
    }
    flush(&mut field, &mut out, &mut fresh);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::matching::Bindings;

    // The bindings a well-formed `new/8` produces, with overrides applied.
    fn bindings(overrides: &[(&str, &str)]) -> AgentResolving {
        let mut map = Bindings::new();
        for (var, value) in [
            ("id", "job7"),
            ("origin", "hr_in"),
            ("origin_pattern", "hr(?p,?v)"),
            ("target", "outbox"),
            ("target_pattern", "mean(?p,?v)"),
            ("operation", "mean"),
            ("agg", "v"),
            ("window", "600"),
        ] {
            map.insert(var.into(), value.into());
        }
        for (var, value) in overrides {
            map.insert((*var).into(), (*value).into());
        }
        AgentResolving::new(map)
    }

    fn reason(overrides: &[(&str, &str)]) -> String {
        Directive::from_bindings(&bindings(overrides)).unwrap_err().reason
    }

    #[test]
    fn template_should_be_the_eight_variable_new_term() {
        let template = Directive::template();
        assert_eq!(template.functor(), NEW);
        assert_eq!(template.arity(), 8);
        assert!(!template.is_closed());
    }

    #[test]
    fn from_bindings_should_build_a_directive() {
        let directive = Directive::from_bindings(&bindings(&[])).unwrap();

        assert_eq!(&*directive.id, "job7");
        assert_eq!(directive.origin, Leaf::atom("hr_in"));
        assert_eq!(directive.target, Leaf::atom("outbox"));
        assert_eq!(directive.operation, Operation::Mean);
        assert_eq!(&*directive.agg_var, "v");
        assert_eq!(directive.window, Duration::from_secs(600));
    }

    #[test]
    fn from_bindings_should_reject_a_missing_field() {
        let mut map = Bindings::new();
        map.insert("id".into(), "job7".into());
        let rejection = Directive::from_bindings(&AgentResolving::new(map)).unwrap_err();

        assert_eq!(rejection.id.as_deref(), Some("job7"));
        assert!(rejection.reason.contains("did not bind"));
    }

    #[test]
    fn from_bindings_should_reject_an_unparsable_origin_pattern() {
        assert!(reason(&[("origin_pattern", "hr(")]).contains("origin pattern"));
    }

    #[test]
    fn from_bindings_should_reject_an_unparsable_target_pattern() {
        assert!(reason(&[("target_pattern", "mean(")]).contains("target pattern"));
    }

    #[test]
    fn from_bindings_should_reject_a_pattern_written_with_spaces() {
        // The grammar is whitespace-sensitive, and the reason must say so.
        let message = reason(&[("origin_pattern", "hr(?p, ?v)")]);
        assert!(message.contains("no spaces"), "got {message}");
    }

    #[test]
    fn from_bindings_should_reject_an_unknown_operation() {
        assert!(reason(&[("operation", "median")]).contains("unknown operation median"));
    }

    #[test]
    fn from_bindings_should_reject_a_non_integer_window() {
        assert!(reason(&[("window", "ten")]).contains("positive whole number"));
    }

    #[test]
    fn from_bindings_should_reject_a_zero_window() {
        assert!(reason(&[("window", "0")]).contains("positive whole number"));
    }

    #[test]
    fn from_bindings_should_reject_an_aggregated_variable_absent_from_the_origin() {
        assert!(reason(&[("agg", "z")]).contains("does not appear"));
    }

    #[test]
    fn from_bindings_should_reject_a_repeated_aggregated_variable() {
        let message = reason(&[("origin_pattern", "hr(?v,?v)")]);
        assert!(message.contains("more than once"), "got {message}");
    }

    #[test]
    fn from_bindings_should_reject_a_target_variable_the_origin_cannot_bind() {
        let message = reason(&[("target_pattern", "mean(?ward,?v)")]);
        assert!(message.contains("?ward"), "got {message}");
    }

    #[test]
    fn from_bindings_should_reject_a_target_that_would_feed_its_own_origin() {
        let message = reason(&[("target", "hr_in"), ("target_pattern", "hr(?p,?v)")]);
        assert!(message.contains("re-consumed"), "got {message}");
    }

    #[test]
    fn from_bindings_should_allow_the_same_blackboard_under_another_signature() {
        // Same board is fine as long as the output cannot match the input.
        let directive =
            Directive::from_bindings(&bindings(&[("target", "hr_in")])).unwrap();
        assert_eq!(directive.target, Leaf::atom("hr_in"));
    }

    #[test]
    fn from_bindings_should_rewrite_a_bare_underscore_into_a_variable() {
        let directive = Directive::from_bindings(&bindings(&[
            ("origin_pattern", "hr(_,?v)"),
            ("target_pattern", "mean(?v)"),
        ]))
        .unwrap();

        // The `_` became a variable, so it matches any patient…
        assert!(!directive.origin_pattern.is_closed());
        // …but it does not group, because the target never names it.
        assert_eq!(directive.group_vars().len(), 1);
    }

    #[test]
    fn from_bindings_should_not_treat_two_underscores_as_the_same_variable() {
        // `?_,?_` would demand both fields be equal; distinct names must not.
        let directive = Directive::from_bindings(&bindings(&[
            ("origin_pattern", "hr(_,_,?v)"),
            ("target_pattern", "mean(?v)"),
        ]))
        .unwrap();

        let names: Vec<_> = vars_of(&directive.origin_pattern).map(|n| n.to_string()).collect();
        assert_eq!(names.len(), 3);
        assert_ne!(names[0], names[1], "each wildcard must be independent");
    }

    #[test]
    fn group_vars_should_exclude_the_aggregated_variable() {
        let directive = Directive::from_bindings(&bindings(&[])).unwrap();
        assert_eq!(directive.group_vars(), vec![Box::<str>::from("p")]);
    }

    #[test]
    fn group_vars_should_preserve_the_pattern_order() {
        let directive = Directive::from_bindings(&bindings(&[
            ("origin_pattern", "hr(?ward,?bed,?v)"),
            ("target_pattern", "mean(?ward,?bed,?v)"),
        ]))
        .unwrap();

        assert_eq!(
            directive.group_vars(),
            vec![Box::<str>::from("ward"), Box::<str>::from("bed")]
        );
    }

    #[test]
    fn added_should_be_the_one_field_registration_term() {
        let directive = Directive::from_bindings(&bindings(&[])).unwrap();
        assert_eq!(directive.added(), Term::new(ADDED, vec![Leaf::atom("job7")]));
        assert_eq!(added("job7"), directive.added());
    }

    #[test]
    fn rejected_should_carry_the_reason_as_an_atom() {
        let term = rejected("job7", "unknown operation median");
        assert_eq!(term.functor(), REJECTED);
        assert_eq!(term.arity(), 2);
        assert!(term.is_closed());
    }

    #[test]
    fn rejected_should_strip_a_quote_from_the_reason() {
        // A quoted atom's body cannot contain the delimiter, and has no escape.
        let term = rejected("job7", r#"the "origin" pattern"#);
        assert_eq!(term.args[1], Leaf::atom("the 'origin' pattern"));
    }

    #[test]
    fn expand_wildcards_should_leave_a_pattern_without_underscores_alone() {
        assert_eq!(expand_wildcards("hr(?p,?v)"), "hr(?p,?v)");
        assert_eq!(expand_wildcards("alarm"), "alarm");
    }

    #[test]
    fn expand_wildcards_should_not_touch_an_underscore_inside_a_name() {
        // Only a field that is exactly `_` is a wildcard.
        assert_eq!(expand_wildcards("hr(?bed_id,?v)"), "hr(?bed_id,?v)");
        assert_eq!(expand_wildcards("hr(_x,?v)"), "hr(_x,?v)");
    }

    #[test]
    fn expand_wildcards_should_number_each_wildcard_distinctly() {
        assert_eq!(expand_wildcards("hr(_,_,?v)"), "hr(?__0,?__1,?v)");
    }
}
