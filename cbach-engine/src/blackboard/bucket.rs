use tokio::sync::oneshot::Sender;

use cbach_core::model::{coordination_error::CoordinationError, matching::matches};

use crate::model::{
    media::Media,
    task::Task,
    action::Primitive::{Tell, Get, Ask, Nask},
};

/// The response channel parked for a suspended operation.
type Responder = Sender<Result<Media, CoordinationError>>;

pub type SuspensionId = u64;

pub trait SuspensionBucketTrait {

    /// Create an empty bucket.
    fn new() -> Self;

    /// Suspend a task
    fn push(&mut self, task: Task);

    /// Suspend an ask 
    fn push_ask(&mut self, template: Media, multiplicity: u32, responder: Responder) -> SuspensionId;

    /// Suspend a get
    fn push_get(&mut self, template: Media, multiplicity: u32, responder: Responder) -> SuspensionId;

    /// Suspend a nask
    fn push_nask(&mut self, template: Media, multiplicity: u32, responder: Responder) -> SuspensionId;

    /// Remove the parked operation with handle `id`, returning its responder if it
    /// is still parked (a wake may already have taken it, in which case `None`).
    fn remove(&mut self, id: SuspensionId) -> Option<Responder>;

    /// Wake every suspended ask that mach term
    fn wake_asks(&mut self, term: &Media, available: u32);

    /// Remove and return one suspended get on term
    fn take_ready_get(&mut self, term: &Media, available: u32) -> Option<(u32, Responder)>;

    /// Wake every suspended nask on term
    fn wake_nasks(&mut self, has_match: impl Fn(&Media, u32) -> bool);
}

type Entry = (SuspensionId, Media, u32, Responder);

pub struct SuspensionBucket {
    ask: Vec<Entry>,
    get: Vec<Entry>,
    nask: Vec<Entry>,
    next_id: SuspensionId,
}

impl SuspensionBucket {
    // Allocate the next suspension handle for this bucket.
    fn next(&mut self) -> SuspensionId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

impl SuspensionBucketTrait for SuspensionBucket {

    fn new() -> Self {
        Self { ask: Vec::new(), get: Vec::new(), nask: Vec::new(), next_id: 0 }
    }

    fn push(&mut self, task: Task) {
        let Task { action, res_chanel, .. } = task;
        let m = action.multiplicity;
        match action.primitive {
            Tell => panic!("Tell isn't suppose to be suspended"),
            Get => { self.push_get(action.media, m, res_chanel); }
            Ask => { self.push_ask(action.media, m, res_chanel); }
            Nask => { self.push_nask(action.media, m, res_chanel); }
        }
    }

    fn push_ask(&mut self, template: Media, multiplicity: u32, responder: Responder) -> SuspensionId {
        let id = self.next();
        self.ask.push((id, template, multiplicity, responder));
        id
    }

    fn push_get(&mut self, template: Media, multiplicity: u32, responder: Responder) -> SuspensionId {
        let id = self.next();
        self.get.push((id, template, multiplicity, responder));
        id
    }

    fn push_nask(&mut self, template: Media, multiplicity: u32, responder: Responder) -> SuspensionId {
        let id = self.next();
        self.nask.push((id, template, multiplicity, responder));
        id
    }

    fn remove(&mut self, id: SuspensionId) -> Option<Responder> {
        for queue in [&mut self.ask, &mut self.get, &mut self.nask] {
            if let Some(pos) = queue.iter().position(|(entry_id, _, _, _)| *entry_id == id) {
                let (_, _, _, responder) = queue.remove(pos);
                return Some(responder);
            }
        }
        None
    }

    fn wake_asks(&mut self, term: &Media, available: u32) {
        let mut i = 0;
        while i < self.ask.len() {
            let (_, template, m, _) = &self.ask[i];
            if *m <= available && matches(template, term).is_some() {
                let (_, _, _, responder) = self.ask.remove(i);
                let _ = responder.send(Ok(term.clone()));
            } else {
                i += 1;
            }
        }
    }

    fn take_ready_get(&mut self, term: &Media, available: u32) -> Option<(u32, Responder)> {
        let pos = self.get.iter().position(|(_, template, m, _)| {
            *m <= available && matches(template, term).is_some()
        })?;
        let (_, _, m, responder) = self.get.remove(pos);
        Some((m, responder))
    }

    fn wake_nasks(&mut self, has_match: impl Fn(&Media, u32) -> bool) {
        let mut i = 0;
        while i < self.nask.len() {
            let (_, template, m, _) = &self.nask[i];
            if has_match(template, *m) {
                i += 1;
            } else {
                let (_, template, _, responder) = self.nask.remove(i);
                let _ = responder.send(Ok(template));
            }
        }
    }
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_core::model::term::Leaf;
    use tokio::sync::oneshot;

    fn f(arg: &str) -> Media {
        Media::new("f", vec![Leaf::atom(arg)])
    }

    fn f_var() -> Media {
        Media::new("f", vec![Leaf::var("x")])
    }

    fn received(rx: &mut oneshot::Receiver<Result<Media, CoordinationError>>) -> Option<Media> {
        match rx.try_recv() {
            Ok(Ok(term)) => Some(term),
            _ => None,
        }
    }

    // Deliver `term` to ready gets the way the blackboard does: take a ready get,
    // skip a dead receiver, otherwise send and draw `available` down. Returns how
    // many occurrences were handed to live gets.
    fn deliver_ready_gets(bucket: &mut SuspensionBucket, term: &Media, mut available: u32) -> u32 {
        let mut consumed = 0;
        while let Some((m, responder)) = bucket.take_ready_get(term, available) {
            if responder.is_closed() {
                continue; // dead receiver: discard, consume nothing
            }
            let _ = responder.send(Ok(term.clone()));
            available -= m;
            consumed += m;
        }
        consumed
    }

    // --- ask ---

    #[test]
    fn wake_asks_should_wake_a_matching_template() {
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel();
        bucket.push_ask(f_var(), 1, tx);

        bucket.wake_asks(&f("a"), 1);

        assert_eq!(received(&mut rx), Some(f("a")));
    }

    #[test]
    fn wake_asks_should_not_wake_a_non_matching_template() {
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        bucket.push_ask(f("a"), 1, tx);

        bucket.wake_asks(&f("b"), 1);

        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn wake_asks_should_not_wake_below_the_multiplicity() {
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        bucket.push_ask(f_var(), 3, tx);

        bucket.wake_asks(&f("a"), 2); // only 2 available, ask needs 3
        assert!(rx.try_recv().is_err());
        bucket.wake_asks(&f("a"), 3); // now 3 available
        assert_eq!(received(&mut rx), Some(f("a")));
    }

    #[test]
    fn wake_asks_should_not_panic_when_empty() {
        let mut bucket = SuspensionBucket::new();
        bucket.wake_asks(&f("a"), 1);
    }

    // --- get ---

    #[test]
    fn take_ready_get_should_hand_over_a_matching_get() {
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel();
        bucket.push_get(f_var(), 1, tx);

        assert_eq!(deliver_ready_gets(&mut bucket, &f("a"), 1), 1);
        assert_eq!(received(&mut rx), Some(f("a")));
    }

    #[test]
    fn take_ready_get_should_return_none_when_none_match() {
        let mut bucket = SuspensionBucket::new();
        let (tx, _rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        bucket.push_get(f("a"), 1, tx);

        assert!(bucket.take_ready_get(&f("b"), 1).is_none());
    }

    #[test]
    fn take_ready_get_should_not_hand_over_a_get_needing_more_than_available() {
        let mut bucket = SuspensionBucket::new();
        let (tx, _rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        bucket.push_get(f_var(), 3, tx);

        assert!(bucket.take_ready_get(&f("a"), 2).is_none(), "get needs 3, only 2 available");
        assert!(bucket.take_ready_get(&f("a"), 3).is_some(), "3 available now");
    }

    #[test]
    fn deliver_ready_gets_should_skip_a_dead_receiver() {
        let mut bucket = SuspensionBucket::new();
        let (tx_dead, rx_dead) = oneshot::channel::<Result<Media, CoordinationError>>();
        drop(rx_dead);
        let (tx_live, mut rx_live) = oneshot::channel::<Result<Media, CoordinationError>>();
        bucket.push_get(f_var(), 1, tx_dead);
        bucket.push_get(f_var(), 1, tx_live);

        // Two occurrences available; the dead get consumes none, the live one is served.
        assert_eq!(deliver_ready_gets(&mut bucket, &f("a"), 2), 1);
        assert_eq!(received(&mut rx_live), Some(f("a")));
    }

    // --- nask ---

    #[test]
    fn wake_nasks_should_wake_when_no_longer_matching() {
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel();
        bucket.push_nask(f_var(), 1, tx);

        // The store no longer has enough → wake.
        bucket.wake_nasks(|_, _| false);

        assert_eq!(received(&mut rx), Some(f_var()));
    }

    #[test]
    fn wake_nasks_should_keep_those_still_matching() {
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        bucket.push_nask(f_var(), 1, tx);

        bucket.wake_nasks(|_, _| true);

        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn wake_nasks_should_pass_the_multiplicity_to_the_predicate() {
        // nask(t[3]) should wake once fewer than 3 remain: the predicate is called
        // with the entry's multiplicity.
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        bucket.push_nask(f_var(), 3, tx);

        bucket.wake_nasks(|_, m| m <= 2); // "still has ≥ m" only when m ≤ 2; here m = 3 → wake
        assert_eq!(received(&mut rx), Some(f_var()));
    }

    // --- push (task dispatch) ---

    #[test]
    fn push_should_dispatch_each_suspendable_action() {
        use crate::model::action::Action;

        let mut bucket = SuspensionBucket::new();
        let (ask, mut ask_rx) = Task::new(Action::ask(f_var()));
        let (get, mut get_rx) = Task::new(Action::get(f_var()));
        let (nask, mut nask_rx) = Task::new(Action::nask(f_var()));

        bucket.push(ask);
        bucket.push(get);
        bucket.push(nask);

        bucket.wake_asks(&f("a"), 1);
        assert_eq!(received(&mut ask_rx), Some(f("a")));
        assert_eq!(deliver_ready_gets(&mut bucket, &f("a"), 1), 1);
        assert_eq!(received(&mut get_rx), Some(f("a")));
        bucket.wake_nasks(|_, _| false);
        assert_eq!(received(&mut nask_rx), Some(f_var()));
    }

    #[test]
    fn push_should_carry_the_multiplicity() {
        use crate::model::action::Action;

        let mut bucket = SuspensionBucket::new();
        let (get, mut get_rx) = Task::new(Action::get(f_var()).dense(3));
        bucket.push(get);

        // Needs 3: 2 available won't serve it, 3 will.
        assert_eq!(deliver_ready_gets(&mut bucket, &f("a"), 2), 0);
        assert_eq!(deliver_ready_gets(&mut bucket, &f("a"), 3), 3);
        assert_eq!(received(&mut get_rx), Some(f("a")));
    }

    #[test]
    #[should_panic]
    fn push_should_panic_on_a_tell() {
        use crate::model::action::Action;

        let mut bucket = SuspensionBucket::new();
        let (task, _rx) = Task::new(Action::tell(f("a")));
        bucket.push(task);
    }

    // --- remove (timeout eviction) ---

    #[test]
    fn remove_should_return_the_responder_of_a_parked_operation() {
        let mut bucket = SuspensionBucket::new();
        let (tx, mut rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        let id = bucket.push_ask(f_var(), 1, tx);

        let responder = bucket.remove(id).expect("still parked");
        let _ = responder.send(Err(CoordinationError::Timeout("ask".into())));
        assert!(matches!(rx.try_recv(), Ok(Err(CoordinationError::Timeout(_)))));
    }

    #[test]
    fn remove_should_return_none_after_a_wake_took_the_entry() {
        let mut bucket = SuspensionBucket::new();
        let (tx, _rx) = oneshot::channel::<Result<Media, CoordinationError>>();
        let id = bucket.push_ask(f_var(), 1, tx);

        bucket.wake_asks(&f("a"), 1); // the wake removes the entry
        assert!(bucket.remove(id).is_none(), "a stale timeout must find nothing");
    }

    #[test]
    fn remove_should_target_only_its_own_id() {
        let mut bucket = SuspensionBucket::new();
        let (tx1, _rx1) = oneshot::channel::<Result<Media, CoordinationError>>();
        let (tx2, mut rx2) = oneshot::channel::<Result<Media, CoordinationError>>();
        let id1 = bucket.push_get(f_var(), 1, tx1);
        let _id2 = bucket.push_get(f_var(), 1, tx2);

        // Removing id1 must leave id2's get parked and wakeable.
        assert!(bucket.remove(id1).is_some());
        assert_eq!(deliver_ready_gets(&mut bucket, &f("a"), 1), 1);
        assert_eq!(received(&mut rx2), Some(f("a")));
    }
}
