//! One tumbling window, with one [`Accumulator`] per grouping key.
//!
//! [`Window::flush`] emits one term per group and clears the map, so memory
//! stays proportional to the keys seen in the current window, not to all the
//! keys ever seen. A silent window emits nothing, because emitting a zero for a
//! quiet key would mean keeping the keys across windows.

use std::collections::HashMap;
use std::sync::Arc;

use cbach_core::model::{
    matching::{Bindings, apply},
    term::Term,
};

use crate::accumulator::Accumulator;
use crate::model::directive::Directive;

/// The values of a sample's grouping variables, in pattern order.
pub type GroupKey = Vec<Box<str>>;

/// The accumulators of one tumbling window.
pub struct Window {
    directive: Arc<Directive>,
    groups: HashMap<GroupKey, Accumulator>,
    dropped: u64,
}

impl Window {
    /// An empty window for `directive`.
    pub fn new(directive: Arc<Directive>) -> Self {
        Self { directive, groups: HashMap::new(), dropped: 0 }
    }

    /// Fold one consumed sample in, keyed by its grouping variables.
    ///
    /// # Arguments
    ///
    /// - `bindings`: what the sample's `get` returned.
    ///
    /// # Returns
    ///
    /// `false` if the sample cannot be used, because a binding is missing or
    /// because the operation cannot fold the value. Such a sample is counted in
    /// [`dropped`](Window::dropped).
    pub fn accept(&mut self, bindings: &Bindings) -> bool {
        let Some(value) = bindings.get(&self.directive.agg_var) else {
            self.dropped += 1;
            return false;
        };

        let mut key = GroupKey::with_capacity(self.directive.group_vars().len());
        for name in self.directive.group_vars() {
            let Some(bound) = bindings.get(&name) else {
                self.dropped += 1;
                return false;
            };
            key.push(bound.clone());
        }

        let operation = self.directive.operation;
        let accepted = self
            .groups
            .entry(key)
            .or_insert_with(|| Accumulator::new(operation))
            .accept(value);

        if !accepted {
            self.dropped += 1;
        }
        accepted
    }

    /// The terms this window emits, resetting it.
    ///
    /// # Returns
    ///
    /// One closed term per group that accepted at least one value, shaped by the
    /// directive's target pattern. Empty when nothing was accepted.
    pub fn flush(&mut self) -> Vec<Term> {
        let group_vars = self.directive.group_vars();
        let mut emitted = Vec::with_capacity(self.groups.len());

        for (key, accumulator) in self.groups.drain() {
            let Some(value) = accumulator.value() else {
                continue;
            };
            let mut bindings = Bindings::new();
            for (name, bound) in group_vars.iter().zip(key) {
                bindings.insert(name.clone(), bound);
            }
            bindings.insert(self.directive.agg_var.clone(), value);
            emitted.push(apply(&self.directive.target_pattern, &bindings));
        }

        self.dropped = 0;
        emitted
    }

    /// How many samples this window could not use.
    ///
    /// Reported once per flush, not once per sample. A sensor that keeps
    /// sending bad values must not turn the log into a hot loop.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// How many distinct groups the window is currently holding.
    pub fn groups(&self) -> usize {
        self.groups.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::agent_resolving::AgentResolving;

    // A directive from `hr(?p,?v)` to `mean(?p,?v)`, with the overrides applied.
    fn directive(overrides: &[(&str, &str)]) -> Arc<Directive> {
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
        Arc::new(Directive::from_bindings(&AgentResolving::new(map)).unwrap())
    }

    fn sample(pairs: &[(&str, &str)]) -> Bindings {
        let mut bindings = Bindings::new();
        for (var, value) in pairs {
            bindings.insert((*var).into(), (*value).into());
        }
        bindings
    }

    // The emitted terms, rendered and sorted so assertions are order-independent.
    fn rendered(window: &mut Window) -> Vec<String> {
        let mut terms: Vec<_> = window.flush().iter().map(Term::to_string).collect();
        terms.sort();
        terms
    }

    #[test]
    fn accept_should_open_one_accumulator_per_group_key() {
        let mut window = Window::new(directive(&[]));
        window.accept(&sample(&[("p", "bed7"), ("v", "70")]));
        window.accept(&sample(&[("p", "bed3"), ("v", "80")]));

        assert_eq!(window.groups(), 2);
    }

    #[test]
    fn accept_should_reuse_the_accumulator_of_a_known_group() {
        let mut window = Window::new(directive(&[]));
        window.accept(&sample(&[("p", "bed7"), ("v", "70")]));
        window.accept(&sample(&[("p", "bed7"), ("v", "72")]));

        assert_eq!(window.groups(), 1);
        assert_eq!(rendered(&mut window), vec!["mean(bed7,71)"]);
    }

    #[test]
    fn accept_should_count_a_sample_whose_value_is_unusable() {
        let mut window = Window::new(directive(&[]));
        assert!(!window.accept(&sample(&[("p", "bed7"), ("v", "sleeping")])));
        assert_eq!(window.dropped(), 1);
    }

    #[test]
    fn accept_should_not_accept_a_sample_missing_the_aggregated_variable() {
        let mut window = Window::new(directive(&[]));
        assert!(!window.accept(&sample(&[("p", "bed7")])));
        assert_eq!(window.dropped(), 1);
    }

    #[test]
    fn accept_should_not_accept_a_sample_missing_a_grouping_variable() {
        let mut window = Window::new(directive(&[]));
        assert!(!window.accept(&sample(&[("v", "70")])));
        assert_eq!(window.dropped(), 1);
    }

    #[test]
    fn flush_should_emit_one_term_per_group() {
        let mut window = Window::new(directive(&[]));
        window.accept(&sample(&[("p", "bed7"), ("v", "70")]));
        window.accept(&sample(&[("p", "bed7"), ("v", "72")]));
        window.accept(&sample(&[("p", "bed3"), ("v", "80")]));

        assert_eq!(rendered(&mut window), vec!["mean(bed3,80)", "mean(bed7,71)"]);
    }

    #[test]
    fn flush_should_apply_the_target_pattern() {
        // The target may reshape and reorder, and may drop a grouping variable.
        let mut window = Window::new(directive(&[("target_pattern", "summary(?v,?p)")]));
        window.accept(&sample(&[("p", "bed7"), ("v", "70")]));

        assert_eq!(rendered(&mut window), vec!["summary(70,bed7)"]);
    }

    #[test]
    fn flush_should_emit_only_closed_terms() {
        // The directive validation already guarantees this. It is asserted here
        // too, because the service refuses an open term.
        let mut window = Window::new(directive(&[]));
        window.accept(&sample(&[("p", "bed7"), ("v", "70")]));

        assert!(window.flush().iter().all(Term::is_closed));
    }

    #[test]
    fn flush_should_emit_nothing_for_an_empty_window() {
        let mut window = Window::new(directive(&[]));
        assert!(window.flush().is_empty());
    }

    #[test]
    fn flush_should_emit_nothing_when_every_sample_was_unusable() {
        let mut window = Window::new(directive(&[]));
        window.accept(&sample(&[("p", "bed7"), ("v", "sleeping")]));

        assert!(window.flush().is_empty());
    }

    #[test]
    fn flush_should_reset_the_groups() {
        let mut window = Window::new(directive(&[]));
        window.accept(&sample(&[("p", "bed7"), ("v", "70")]));
        window.flush();

        assert_eq!(window.groups(), 0);
        assert!(window.flush().is_empty(), "the second window starts empty");
    }

    #[test]
    fn flush_should_not_grow_the_group_map_across_windows() {
        // A key that stops arriving stops using memory.
        let mut window = Window::new(directive(&[]));
        for patient in 0..100 {
            window.accept(&sample(&[("p", &format!("bed{patient}")), ("v", "70")]));
        }
        assert_eq!(window.groups(), 100);

        window.flush();
        window.accept(&sample(&[("p", "bed7"), ("v", "70")]));

        assert_eq!(window.groups(), 1, "only the key seen this window is held");
    }

    #[test]
    fn flush_should_clear_the_dropped_tally() {
        let mut window = Window::new(directive(&[]));
        window.accept(&sample(&[("p", "bed7"), ("v", "sleeping")]));
        window.flush();

        assert_eq!(window.dropped(), 0);
    }

    #[test]
    fn window_should_group_by_every_non_aggregated_variable() {
        let mut window = Window::new(directive(&[
            ("origin_pattern", "hr(?ward,?bed,?v)"),
            ("target_pattern", "mean(?ward,?bed,?v)"),
        ]));
        window.accept(&sample(&[("ward", "a"), ("bed", "1"), ("v", "70")]));
        window.accept(&sample(&[("ward", "a"), ("bed", "2"), ("v", "80")]));
        window.accept(&sample(&[("ward", "a"), ("bed", "1"), ("v", "72")]));

        assert_eq!(rendered(&mut window), vec!["mean(a,1,71)", "mean(a,2,80)"]);
    }
}
