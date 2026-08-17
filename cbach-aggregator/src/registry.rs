//! # Registry
//!
//! Which job identifiers are live.
//!
//! The in-memory set is **authoritative**; the `added(ID)` terms on the control
//! blackboard are its **observable reflection**. That is deliberately the same
//! split as the service's blackboard registry (step 4), and it inherits the same
//! known hole: any agent may consume the reflection. Here that hole is the
//! feature — consuming `added(ID)` is how a requester cancels — but it also means
//! any *other* client can cancel a job it did not install. Closing that needs
//! access policies, which the project does not yet have.
//!
//! The capacity bound is not decoration. Each job holds two parked connections,
//! and jobs are installed by anyone who can write to the control blackboard, so
//! an uncapped registry is a file-descriptor exhaustion vector.
//!
//! ## Example
//!
//! ```rust
//! use cbach_aggregator::registry::{JobRegistry, Jobs};
//!
//! let jobs = Jobs::new(2);
//! assert!(jobs.claim("job7").is_ok());
//! assert!(jobs.claim("job7").is_err(), "an identifier is claimed once");
//! ```

use std::collections::HashSet;
use std::sync::Mutex;

/// The live job identifiers.
pub trait JobRegistry: Send + Sync {
    /// Claim `id` for a new job.
    ///
    /// # Errors
    ///
    /// The reason it could not be claimed, phrased for the requester.
    fn claim(&self, id: &str) -> Result<(), String>;

    /// Release `id`, whether or not it was claimed.
    fn release(&self, id: &str);

    /// How many jobs are live.
    fn live(&self) -> usize;
}

/// The in-memory [`JobRegistry`].
pub struct Jobs {
    capacity: usize,
    ids: Mutex<HashSet<Box<str>>>,
}

impl Jobs {
    /// A registry admitting at most `capacity` concurrent jobs.
    pub fn new(capacity: usize) -> Self {
        Self { capacity, ids: Mutex::new(HashSet::new()) }
    }

    /// The most jobs this registry will admit.
    pub fn capacity(&self) -> usize {
        self.capacity
    }
}

impl JobRegistry for Jobs {
    fn claim(&self, id: &str) -> Result<(), String> {
        let mut ids = self.ids.lock().expect("the registry lock is never poisoned");
        if ids.contains(id) {
            return Err(format!("{id} is already running"));
        }
        if ids.len() >= self.capacity {
            return Err(format!(
                "the aggregator is at capacity ({} jobs); cancel one or raise CBACH_AGG_JOBS",
                self.capacity
            ));
        }
        ids.insert(id.into());
        Ok(())
    }

    fn release(&self, id: &str) {
        self.ids.lock().expect("the registry lock is never poisoned").remove(id);
    }

    fn live(&self) -> usize {
        self.ids.lock().expect("the registry lock is never poisoned").len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_should_admit_a_fresh_identifier() {
        let jobs = Jobs::new(4);
        assert!(jobs.claim("job7").is_ok());
        assert_eq!(jobs.live(), 1);
    }

    #[test]
    fn claim_should_refuse_a_duplicate_identifier() {
        let jobs = Jobs::new(4);
        jobs.claim("job7").unwrap();

        let refusal = jobs.claim("job7").unwrap_err();

        assert!(refusal.contains("already running"));
        assert_eq!(jobs.live(), 1);
    }

    #[test]
    fn claim_should_refuse_beyond_the_capacity() {
        let jobs = Jobs::new(1);
        jobs.claim("job7").unwrap();

        let refusal = jobs.claim("job8").unwrap_err();

        assert!(refusal.contains("at capacity"), "got {refusal}");
        assert!(refusal.contains("CBACH_AGG_JOBS"), "the reason must say how to fix it");
    }

    #[test]
    fn release_should_free_the_identifier() {
        let jobs = Jobs::new(1);
        jobs.claim("job7").unwrap();
        jobs.release("job7");

        assert_eq!(jobs.live(), 0);
        assert!(jobs.claim("job7").is_ok(), "a released identifier may be reused");
    }

    #[test]
    fn release_should_ignore_an_unknown_identifier() {
        let jobs = Jobs::new(1);
        jobs.release("never-claimed");
        assert_eq!(jobs.live(), 0);
    }

    #[test]
    fn capacity_should_report_the_bound() {
        assert_eq!(Jobs::new(64).capacity(), 64);
    }
}
