//! The per-functor term store.
//!
//! A store lives inside one functor entry, which is keyed by `(functor, arity)`.
//! Every term it holds therefore shares that functor and arity, so the store keys
//! only on the **field tuple** (`Vec<Leaf>`) — the functor is never repeated. A
//! bare atom is the arity-0 case (the empty field tuple).
//!
//! Queries take a *template* (whose fields may contain variables); the store
//! matches its fields against stored ground field tuples via
//! [`cbach_core::model::matching`]. A result is rebuilt as the template's functor
//! applied to the matched ground fields.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use cbach_core::model::matching::{match_args_into, Bindings};
use cbach_core::model::term::Leaf;

use crate::model::media::Media;
use crate::time::Instant;

pub trait StoreTrait {

    /// Create an empty store.
    fn new() -> Self;

    /// Add `multiplicity` occurrences of the closed `term` (immortal).
    fn tell(&mut self, term: Media, multiplicity: u32);

    /// Add `multiplicity` occurrences of the closed `term`, each expiring at
    /// `deadline`.
    fn tell_timed(&mut self, term: Media, multiplicity: u32, deadline: Instant);

    /// Return a stored term matching `template`, provided some matching key has at
    /// least `multiplicity` occurrences (non-destructive).
    fn ask(&self, template: &Media, multiplicity: u32) -> Option<Media>;

    /// Remove `multiplicity` occurrences of a key matching `template` and return
    /// that term, provided the key has at least that many — atomically (all or
    /// nothing). Consuming also cancels the `multiplicity` earliest pending expiries
    /// for the key, so the consumed occurrences are the most-perishable ones.
    fn get(&mut self, template: &Media, multiplicity: u32) -> Option<Media>;

    /// `true` if some key matching `template` has at least `multiplicity`
    /// occurrences (drives `nask`, which succeeds when this is `false`).
    fn has_match(&self, template: &Media, multiplicity: u32) -> bool;

    /// The number of occurrences of the exact ground key `term` (0 if absent).
    /// Used to wake dense asks/gets against the count just changed by a `tell`.
    fn count(&self, term: &Media) -> u32;

    /// Remove every occurrence of `term` whose deadline has passed by `now`,
    /// returning `true` if any were removed (so the caller can wake nasks).
    fn expire_due(&mut self, term: &Media, now: Instant) -> bool;

    /// Remove every term.
    fn clear_store(&mut self);

    /// Print the store (debugging aid).
    fn print_store(&self);
}

/// An in-memory multiset of field tuples, keyed by the tuple, valued by the
/// number of occurrences.
///
/// The count is unchanged from the untimed store; timed occurrences are shadowed
/// by a sibling per-key min-heap of expiry deadlines. The invariant
/// `immortal(key) = occurrences[key] − expiries[key].len()` is preserved by every
/// operation, so an untimed term never touches the heap (a million immortal tells
/// cost one integer).
pub struct Store {
    occurrences: HashMap<Vec<Leaf>, u32>,
    expiries: HashMap<Vec<Leaf>, BinaryHeap<Reverse<Instant>>>,
}

// Rebuild a result term as the template's functor applied to the matched fields.
fn rebuild(template: &Media, matched_args: Vec<Leaf>) -> Media {
    Media::new(template.functor.clone(), matched_args)
}

// Whether the template fields match the stored (ground) fields, threading the
// variables so a repeated variable must bind consistently.
fn args_match(template_args: &[Leaf], stored_args: &[Leaf]) -> bool {
    let mut bindings = Bindings::new();
    match_args_into(template_args, stored_args, &mut bindings)
}

impl StoreTrait for Store {

    fn new() -> Store {
        Store { occurrences: HashMap::new(), expiries: HashMap::new() }
    }

    fn tell(&mut self, term: Media, multiplicity: u32) {
        // The blackboard rejects open terms, so `term` is closed here.
        self.occurrences
            .entry(term.args)
            .and_modify(|count| *count = Self::safe_add(*count, multiplicity))
            .or_insert(multiplicity);
    }

    fn tell_timed(&mut self, term: Media, multiplicity: u32, deadline: Instant) {
        let heap = self.expiries.entry(term.args.clone()).or_default();
        for _ in 0..multiplicity {
            heap.push(Reverse(deadline));
        }
        self.occurrences
            .entry(term.args)
            .and_modify(|count| *count = Self::safe_add(*count, multiplicity))
            .or_insert(multiplicity);
    }

    fn ask(&self, template: &Media, multiplicity: u32) -> Option<Media> {
        self.occurrences
            .iter()
            .find(|(stored, count)| **count >= multiplicity && args_match(&template.args, stored))
            .map(|(matched, _)| rebuild(template, matched.clone()))
    }

    fn get(&mut self, template: &Media, multiplicity: u32) -> Option<Media> {
        let key = self
            .occurrences
            .iter()
            .find(|(stored, count)| **count >= multiplicity && args_match(&template.args, stored))
            .map(|(stored, _)| stored.clone())?;
        // Atomic: the key was checked to hold at least `multiplicity`.
        let count = self.occurrences.get_mut(&key).unwrap();
        *count -= multiplicity;
        if *count == 0 {
            self.occurrences.remove(&key);
        }
        // Cancel the `multiplicity` earliest pending expiries: the consumed
        // occurrences are charged against the most-perishable timed ones.
        if let Some(heap) = self.expiries.get_mut(&key) {
            for _ in 0..multiplicity {
                if heap.pop().is_none() {
                    break;
                }
            }
            if heap.is_empty() {
                self.expiries.remove(&key);
            }
        }
        Some(rebuild(template, key))
    }

    fn has_match(&self, template: &Media, multiplicity: u32) -> bool {
        self.occurrences
            .iter()
            .any(|(stored, &count)| count >= multiplicity && args_match(&template.args, stored))
    }

    fn count(&self, term: &Media) -> u32 {
        self.occurrences.get(&term.args).copied().unwrap_or(0)
    }

    fn expire_due(&mut self, term: &Media, now: Instant) -> bool {
        let key = &term.args;
        let mut removed = 0u32;
        if let Some(heap) = self.expiries.get_mut(key) {
            while heap.peek().is_some_and(|Reverse(deadline)| *deadline <= now) {
                heap.pop();
                removed += 1;
            }
            if heap.is_empty() {
                self.expiries.remove(key);
            }
        }
        if removed > 0 {
            if let Some(count) = self.occurrences.get_mut(key) {
                *count = count.saturating_sub(removed);
                if *count == 0 {
                    self.occurrences.remove(key);
                }
            }
        }
        removed > 0
    }

    fn clear_store(&mut self) {
        self.occurrences.clear();
        self.expiries.clear();
    }

    fn print_store(&self) {
        println!("=== Store ===");
        for (args, count) in self.occurrences.iter() {
            println!("{:?}: {}", args, count);
        }
    }
}

impl Store {

    // Add to a count, saturating at u32::MAX.
    fn safe_add(count: u32, amount: u32) -> u32 {
        count.saturating_add(amount)
    }
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;

    // All terms in one store share a functor; tests use `f` with varying fields.
    fn f(args: Vec<Leaf>) -> Media {
        Media::new("f", args)
    }

    fn ground(arg: &str) -> Media {
        f(vec![Leaf::atom(arg)])
    }

    fn template_var() -> Media {
        f(vec![Leaf::var("x")])
    }

    // --- tell / ask ---

    #[test]
    fn ask_should_find_a_stored_term_by_exact_match() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        assert_eq!(store.ask(&ground("a"), 1), Some(ground("a")));
    }

    #[test]
    fn ask_should_match_a_variable_template() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        assert_eq!(store.ask(&template_var(), 1), Some(ground("a")));
    }

    #[test]
    fn ask_should_be_non_destructive() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        assert!(store.ask(&template_var(), 1).is_some());
        assert!(store.ask(&template_var(), 1).is_some());
    }

    #[test]
    fn ask_should_return_none_when_no_term_matches() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        assert!(store.ask(&ground("b"), 1).is_none());
    }

    // --- get ---

    #[test]
    fn get_should_remove_one_matching_occurrence() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        store.tell(ground("a"), 1);
        assert_eq!(store.get(&template_var(), 1), Some(ground("a")));
        assert!(store.ask(&ground("a"), 1).is_some());
        assert_eq!(store.get(&ground("a"), 1), Some(ground("a")));
        assert!(store.ask(&ground("a"), 1).is_none());
    }

    #[test]
    fn get_should_return_none_when_no_term_matches() {
        let mut store = Store::new();
        assert!(store.get(&template_var(), 1).is_none());
    }

    // --- has_match (nask) ---

    #[test]
    fn has_match_should_report_presence_and_absence() {
        let mut store = Store::new();
        assert!(!store.has_match(&template_var(), 1));
        store.tell(ground("a"), 1);
        assert!(store.has_match(&template_var(), 1));
        store.get(&ground("a"), 1);
        assert!(!store.has_match(&template_var(), 1));
    }

    // --- atoms at the root (arity 0) ---

    #[test]
    fn an_atom_should_be_stored_and_matched() {
        let mut store = Store::new();
        store.tell(Media::atom("alice"), 1);
        assert_eq!(store.ask(&Media::atom("alice"), 1), Some(Media::atom("alice")));
        assert!(store.has_match(&Media::atom("alice"), 1));
        assert_eq!(store.get(&Media::atom("alice"), 1), Some(Media::atom("alice")));
        assert!(!store.has_match(&Media::atom("alice"), 1));
    }

    // --- multi-field templates / multiplicity ---

    #[test]
    fn ask_should_match_a_multi_field_template() {
        let mut store = Store::new();
        // heat(namur, 20) matched by heat(?city, 20)
        store.tell(Media::new("heat", vec![Leaf::atom("namur"), Leaf::atom("20")]), 1);
        let template = Media::new("heat", vec![Leaf::var("city"), Leaf::atom("20")]);
        assert_eq!(
            store.ask(&template, 1),
            Some(Media::new("heat", vec![Leaf::atom("namur"), Leaf::atom("20")]))
        );
    }

    #[test]
    fn tell_should_count_occurrences() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        store.tell(ground("a"), 1);
        assert_eq!(*store.occurrences.get(&vec![Leaf::atom("a")]).unwrap(), 2);
    }

    #[test]
    fn tell_should_saturate_at_max_occurrences() {
        let mut store = Store::new();
        store.occurrences.insert(vec![Leaf::atom("a")], u32::MAX);
        store.tell(ground("a"), 1);
        assert_eq!(*store.occurrences.get(&vec![Leaf::atom("a")]).unwrap(), u32::MAX);
    }

    // --- clear / print ---

    #[test]
    fn clear_store_should_empty_it() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        store.clear_store();
        assert!(store.occurrences.is_empty());
    }

    #[test]
    fn print_store_should_not_panic() {
        let mut store = Store::new();
        store.tell(ground("a"), 1);
        store.print_store();
    }

    // --- timed occurrences (lifetime) ---

    fn at(ms: u64) -> Instant {
        Instant::from_millis(ms)
    }

    #[test]
    fn tell_timed_should_be_visible_before_expiry() {
        let mut store = Store::new();
        store.tell_timed(ground("a"), 1, at(100));
        assert!(store.has_match(&ground("a"), 1));
    }

    #[test]
    fn expire_due_should_remove_a_term_whose_deadline_has_passed() {
        let mut store = Store::new();
        store.tell_timed(ground("a"), 1, at(100));
        assert!(!store.expire_due(&ground("a"), at(99)), "not due yet");
        assert!(store.has_match(&ground("a"), 1));
        assert!(store.expire_due(&ground("a"), at(100)), "due now");
        assert!(!store.has_match(&ground("a"), 1));
    }

    #[test]
    fn expire_due_should_keep_an_immortal_occurrence() {
        let mut store = Store::new();
        store.tell(ground("a"), 1); // immortal
        store.tell_timed(ground("a"), 1, at(100)); // timed
        // The timed one expires; the immortal one survives.
        assert!(store.expire_due(&ground("a"), at(100)));
        assert!(store.has_match(&ground("a"), 1));
        // No further expiry: nothing due.
        assert!(!store.expire_due(&ground("a"), at(1_000)));
        assert!(store.has_match(&ground("a"), 1));
    }

    #[test]
    fn get_should_cancel_the_earliest_pending_expiry() {
        // Immortal + timed; a get consumes the perishable one, so the later expiry
        // must not remove the surviving immortal.
        let mut store = Store::new();
        store.tell_timed(ground("a"), 1, at(100));
        store.tell(ground("a"), 1); // immortal
        assert_eq!(store.get(&ground("a"), 1), Some(ground("a")));
        // The timed occurrence's slot was cancelled by the get.
        assert!(!store.expire_due(&ground("a"), at(100)), "nothing left to expire");
        assert!(store.has_match(&ground("a"), 1), "the immortal survives");
    }

    #[test]
    fn expire_due_should_remove_all_occurrences_due_by_now() {
        let mut store = Store::new();
        store.tell_timed(ground("a"), 1, at(50));
        store.tell_timed(ground("a"), 1, at(100));
        // Advancing to 100 makes both due; one call reaps both.
        assert!(store.expire_due(&ground("a"), at(100)));
        assert!(!store.has_match(&ground("a"), 1));
    }

    #[test]
    fn expire_due_should_report_no_removal_when_nothing_is_due() {
        let mut store = Store::new();
        assert!(!store.expire_due(&ground("a"), at(100)));
    }

    // --- multiplicity (Dense BachT) ---

    #[test]
    fn tell_should_add_m_occurrences() {
        let mut store = Store::new();
        store.tell(ground("a"), 3);
        assert_eq!(*store.occurrences.get(&vec![Leaf::atom("a")]).unwrap(), 3);
    }

    #[test]
    fn ask_should_require_at_least_m() {
        let mut store = Store::new();
        store.tell(ground("a"), 2);
        assert!(store.ask(&ground("a"), 2).is_some(), "2 present, ask for 2");
        assert!(store.ask(&ground("a"), 3).is_none(), "2 present, ask for 3");
    }

    #[test]
    fn get_should_consume_m_atomically() {
        let mut store = Store::new();
        store.tell(ground("a"), 5);
        assert_eq!(store.get(&ground("a"), 3), Some(ground("a")));
        // 2 remain: a get of 3 now fails and consumes nothing.
        assert!(store.get(&ground("a"), 3).is_none());
        assert_eq!(*store.occurrences.get(&vec![Leaf::atom("a")]).unwrap(), 2);
        // …but a get of 2 succeeds and drains the key.
        assert_eq!(store.get(&ground("a"), 2), Some(ground("a")));
        assert!(!store.has_match(&ground("a"), 1));
    }

    #[test]
    fn get_should_return_none_below_m_without_partial_consume() {
        let mut store = Store::new();
        store.tell(ground("a"), 2);
        assert!(store.get(&ground("a"), 3).is_none());
        assert_eq!(*store.occurrences.get(&vec![Leaf::atom("a")]).unwrap(), 2, "nothing consumed");
    }

    #[test]
    fn has_match_should_be_false_below_m() {
        let mut store = Store::new();
        store.tell(ground("a"), 2);
        assert!(store.has_match(&ground("a"), 2));
        assert!(!store.has_match(&ground("a"), 3), "nask(a[3]) succeeds — fewer than 3");
    }

    #[test]
    fn dense_ask_should_pick_a_key_with_enough_and_bind_it() {
        // Two keys; only f(b) has >= 3, so ask(f(?x)[3]) must bind ?x to b.
        let mut store = Store::new();
        store.tell(ground("a"), 2);
        store.tell(ground("b"), 3);
        assert_eq!(store.ask(&template_var(), 3), Some(ground("b")));
    }

    #[test]
    fn dense_get_should_pop_m_pending_expiries() {
        // 3 timed + 1 immortal; get 3 cancels 3 pending, leaving the immortal
        // safe from expiry.
        let mut store = Store::new();
        store.tell_timed(ground("a"), 3, at(100));
        store.tell(ground("a"), 1);
        assert_eq!(store.get(&ground("a"), 3), Some(ground("a")));
        assert!(!store.expire_due(&ground("a"), at(100)), "the 3 timed slots were cancelled");
        assert!(store.has_match(&ground("a"), 1), "the immortal survives");
    }
}
