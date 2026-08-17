pub mod bucket;
pub mod signature;
pub mod store;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use cbach_core::model::coordination_error::CoordinationError;

use crate::handler::TaskHandler;
use crate::model::{
    action::Primitive::{Tell, Ask, Get, Nask},
    media::Media,
    task::Task,
};
use crate::time::{Instant, TimeSource, TokioTimeSource};
use signature::Signature;
use store::StoreTrait;
use bucket::{SuspensionBucketTrait, SuspensionId};

enum Timer {
    Timeout(SuspensionId, Instant),
    Expiry(Media, Instant),
}

struct FunctorEntry<S, BK> {
    store: S,
    bucket: BK,
}

impl<S, BK> FunctorEntry<S, BK>
where
    S: StoreTrait,
    BK: SuspensionBucketTrait,
{
    fn new() -> Self {
        Self { store: S::new(), bucket: BK::new() }
    }
}

/// The blackboard is the coordination data space, partitioned by signature.
///
/// Each entry owns a store slice together with its suspension bucket under a
/// single lock, which makes [`TaskHandler::handle_task`] atomic per signature:
/// operations on different signatures take different entry locks and run
/// concurrently, while operations on the same signature are serialised (required
/// for correct wake-ups). Entries are created on first use. A signature is
/// `(functor, arity)`, so every distinct functor gets its own entry and lock —
/// the per-functor parallelism of the Bach store. See `docs/suspension_bucket.md`.
///
/// The entry map is an `RwLock`: it is read on every task and written only when a
/// functor is seen for the first time. The map lock is *released before* the entry
/// lock is taken, so no thread ever holds both — the discipline that keeps
/// cross-blackboard reactivity (rules) deadlock-free.
pub struct Blackboard<S, BK>
where
    S: StoreTrait,
    BK: SuspensionBucketTrait,
{
    entries: Arc<RwLock<HashMap<Signature, Arc<Mutex<FunctorEntry<S, BK>>>>>>,
    time: Arc<dyn TimeSource>,
}

impl<S, BK> Blackboard<S, BK>
where
    S: StoreTrait,
    BK: SuspensionBucketTrait,
{
    
    
    pub fn new() -> Self {
        Self::with_time(Arc::new(TokioTimeSource::new()))
    }

    /// A blackboard over a given [`TimeSource`] — the seam a test uses to inject a
    /// virtual clock.
    pub fn with_time(time: Arc<dyn TimeSource>) -> Self {
        Self { entries: Arc::new(RwLock::new(HashMap::new())), time }
    }

    /// Resolve (creating it on first use) the entry for `media`'s signature.
    fn entry_for(&self, media: &Media) -> Arc<Mutex<FunctorEntry<S, BK>>> {
        let signature = Signature::of(media);

        // The common case: the functor already has an entry, so a read lock is
        // enough and concurrent tasks on other functors are not serialised.
        if let Some(entry) = self.entries.read().unwrap().get(&signature) {
            return Arc::clone(entry);
        }

        // First use of this functor. `RwLock` has no upgrade, so the read guard is
        // dropped before the write guard is taken; another thread may have created
        // the entry in that gap, hence the double-checking `or_insert_with`.
        let mut entries = self.entries.write().unwrap();
        Arc::clone(
            entries
                .entry(signature)
                .or_insert_with(|| Arc::new(Mutex::new(FunctorEntry::new()))),
        )
    }
}

impl<S, BK> Default for Blackboard<S, BK>
where
    S: StoreTrait,
    BK: SuspensionBucketTrait,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<S, BK> TaskHandler for Blackboard<S, BK>
where
    S: StoreTrait + Send + 'static,
    BK: SuspensionBucketTrait + Send + 'static,
{
    fn handle_task(&self, task: Task) {
        let Task { action, deadline, res_chanel } = task;

        let media = action.media;
        let m = action.multiplicity;

        if action.primitive == Tell && !media.is_closed() {
            let _ = res_chanel.send(Err(CoordinationError::OpenTerm(format!(
                "cannot tell an open term: {media}"
            ))));
            return;
        }

        let entry_arc = self.entry_for(&media);
        let timer = {
            let mut guard = entry_arc.lock().unwrap();
            let entry = &mut *guard;

            match action.primitive {
                Tell => {
                    match deadline {
                        Some(d) => entry.store.tell_timed(media.clone(), m, d),
                        None => entry.store.tell(media.clone(), m),
                    }
                    let mut available = entry.store.count(&media);
                    entry.bucket.wake_asks(&media, available);
                    while let Some((needed, responder)) =
                        entry.bucket.take_ready_get(&media, available)
                    {
                        if responder.is_closed() {
                            continue; // dead receiver consume nothing
                        }
                        let served = entry.store.get(&media, needed).expect("count ≥ needed");
                        available -= needed;
                        let _ = responder.send(Ok(served));
                    }
                    let store = &entry.store;
                    entry.bucket.wake_nasks(|t, mm| store.has_match(t, mm));
                    let _ = res_chanel.send(Ok(media.clone()));
                    deadline.map(|d| Timer::Expiry(media, d))
                }
                Ask => match entry.store.ask(&media, m) {
                    Some(found) => {
                        let _ = res_chanel.send(Ok(found));
                        None
                    }
                    None => {
                        let id = entry.bucket.push_ask(media, m, res_chanel);
                        deadline.map(|d| Timer::Timeout(id, d))
                    }
                },
                Nask => {
                    if entry.store.has_match(&media, m) {
                        let id = entry.bucket.push_nask(media, m, res_chanel);
                        deadline.map(|d| Timer::Timeout(id, d))
                    } else {
                        let _ = res_chanel.send(Ok(media));
                        None
                    }
                }
                Get => match entry.store.get(&media, m) {
                    Some(found) => {
                        // Occurrences were removed wake nasks now below their m.
                        let store = &entry.store;
                        entry.bucket.wake_nasks(|t, mm| store.has_match(t, mm));
                        let _ = res_chanel.send(Ok(found));
                        None
                    }
                    None => {
                        let id = entry.bucket.push_get(media, m, res_chanel);
                        deadline.map(|d| Timer::Timeout(id, d))
                    }
                },
            }
        };

        if let Some(timer) = timer {
            self.arm(entry_arc, timer);
        }
    }
}

impl<S, BK> Blackboard<S, BK>
where
    S: StoreTrait + Send + 'static,
    BK: SuspensionBucketTrait + Send + 'static,
{
    
    fn arm(&self, entry: Arc<Mutex<FunctorEntry<S, BK>>>, timer: Timer) {
        match timer {
            // A parked operation timed out: evict it (if a wake has not already taken it) and fail it. `deadline` is used as the reap cutoff too.
            Timer::Timeout(id, deadline) => {
                self.time.arm(deadline, Box::new(move || {
                    let mut guard = entry.lock().unwrap();
                    if let Some(responder) = guard.bucket.remove(id) {
                        let _ = responder.send(Err(CoordinationError::Timeout(
                            "operation timed out".into(),
                        )));
                    }
                }));
            }
            // A timed `tell` reached its lifetime: reap every occurrence for its key that is due, and wake nasks that no longer have a match.
            Timer::Expiry(term, deadline) => {
                self.time.arm(deadline, Box::new(move || {
                    let mut guard = entry.lock().unwrap();
                    let entry = &mut *guard;
                    if entry.store.expire_due(&term, deadline) {
                        let store = &entry.store;
                        entry.bucket.wake_nasks(|t, mm| store.has_match(t, mm));
                    }
                }));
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
    use crate::model::{action::Action};
    use store::Store;
    use bucket::SuspensionBucket;
    use cbach_core::model::coordination_error::CoordinationError;
    use cbach_core::model::term::Leaf;
    use tokio::sync::oneshot;

    fn blackboard() -> Blackboard<Store, SuspensionBucket> {
        Blackboard::new()
    }

    #[test]
    fn default_should_build_an_empty_blackboard() {
        let bb: Blackboard<Store, SuspensionBucket> = Blackboard::default();
        let (task, mut rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(task);
        assert!(rx.try_recv().is_err(), "a fresh blackboard has nothing to match");
    }

    /// `handle_task` answers synchronously, so a resolved response is available
    /// immediately on the receiver; a suspended one leaves it empty.
    fn recv_ok(rx: &mut oneshot::Receiver<Result<Media, CoordinationError>>) -> Option<Media> {
        match rx.try_recv() {
            Ok(Ok(media)) => Some(media),
            _ => None,
        }
    }

    #[test]
    fn tell_should_respond_and_store() {
        let bb = blackboard();

        let (task, mut rx) = Task::new(Action::tell("token".into()));
        bb.handle_task(task);
        assert_eq!(recv_ok(&mut rx), Some("token".into()));

        // Stored: a subsequent ask is satisfied immediately.
        let (task, mut rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(task);
        assert_eq!(recv_ok(&mut rx), Some("token".into()));
    }

    #[test]
    fn ask_should_suspend_when_absent_then_be_woken_by_tell() {
        let bb = blackboard();

        let (ask_task, mut ask_rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(ask_task);
        assert!(ask_rx.try_recv().is_err(), "ask must suspend while media is absent");

        let (tell_task, _r) = Task::new(Action::tell("token".into()));
        bb.handle_task(tell_task);
        assert_eq!(recv_ok(&mut ask_rx), Some("token".into()));
    }

    #[test]
    fn get_should_suspend_when_absent_then_be_woken_and_consume() {
        let bb = blackboard();

        let (get_task, mut get_rx) = Task::new(Action::get("token".into()));
        bb.handle_task(get_task);
        assert!(get_rx.try_recv().is_err());

        let (tell_task, _r) = Task::new(Action::tell("token".into()));
        bb.handle_task(tell_task);
        assert_eq!(recv_ok(&mut get_rx), Some("token".into()));

        // Consumed by the woken get: a following ask suspends.
        let (ask_task, mut ask_rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(ask_task);
        assert!(ask_rx.try_recv().is_err(), "token must have been consumed by the woken get");
    }

    #[test]
    fn nask_should_respond_when_absent() {
        let bb = blackboard();

        let (task, mut rx) = Task::new(Action::nask("token".into()));
        bb.handle_task(task);
        assert_eq!(recv_ok(&mut rx), Some("token".into()));
    }

    #[test]
    fn nask_should_suspend_when_present_then_be_woken_by_get() {
        let bb = blackboard();

        let (tell_task, _r) = Task::new(Action::tell("token".into()));
        bb.handle_task(tell_task);

        let (nask_task, mut nask_rx) = Task::new(Action::nask("token".into()));
        bb.handle_task(nask_task);
        assert!(nask_rx.try_recv().is_err(), "nask must suspend while media is present");

        let (get_task, _r2) = Task::new(Action::get("token".into()));
        bb.handle_task(get_task);
        assert_eq!(recv_ok(&mut nask_rx), Some("token".into()));
    }

    #[test]
    fn tell_should_not_lose_token_to_a_get_whose_receiver_was_dropped() {
        let bb = blackboard();

        // A get suspends, then its receiver is dropped — as a losing choice
        // branch's cancelled get would be.
        let (get_task, get_rx) = Task::new(Action::get("token".into()));
        bb.handle_task(get_task);
        drop(get_rx);

        // The tell must store the token rather than hand it to the dead get…
        let (tell_task, _t) = Task::new(Action::tell("token".into()));
        bb.handle_task(tell_task);

        // …so a following ask is satisfied immediately.
        let (ask_task, mut ask_rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(ask_task);
        assert_eq!(recv_ok(&mut ask_rx), Some("token".into()));
    }

    #[test]
    fn tell_should_wake_exactly_one_suspended_get() {
        let bb = blackboard();

        let (g1, mut r1) = Task::new(Action::get("token".into()));
        let (g2, mut r2) = Task::new(Action::get("token".into()));
        bb.handle_task(g1);
        bb.handle_task(g2);

        let (tell_task, _r) = Task::new(Action::tell("token".into()));
        bb.handle_task(tell_task);

        let woke = [recv_ok(&mut r1).is_some(), recv_ok(&mut r2).is_some()];
        assert_eq!(woke.iter().filter(|&&x| x).count(), 1, "exactly one get is woken per occurrence");
    }

    // --- si-term behaviour ---

    fn f(arg: &str) -> Media {
        Media::new("f", vec![Leaf::atom(arg)])
    }

    fn f_var() -> Media {
        Media::new("f", vec![Leaf::var("x")])
    }

    #[test]
    fn ask_with_a_template_should_be_woken_by_a_matching_tell() {
        let bb = blackboard();

        let (ask_task, mut ask_rx) = Task::new(Action::ask(f_var()));
        bb.handle_task(ask_task);
        assert!(ask_rx.try_recv().is_err());

        let (tell_task, _t) = Task::new(Action::tell(f("a")));
        bb.handle_task(tell_task);
        assert_eq!(recv_ok(&mut ask_rx), Some(f("a")));
    }

    #[test]
    fn tell_should_reject_an_open_term() {
        let bb = blackboard();
        let (task, mut rx) = Task::new(Action::tell(f_var()));
        bb.handle_task(task);
        assert!(matches!(rx.try_recv(), Ok(Err(CoordinationError::OpenTerm(_)))));
    }

    #[test]
    fn distinct_functors_do_not_interfere() {
        let bb = blackboard();

        let (tell_f, _a) = Task::new(Action::tell(f("a")));
        bb.handle_task(tell_f);

        // A query on functor `g` must not see terms stored under functor `f`.
        let (ask_g, mut rx) =
            Task::new(Action::ask(Media::new("g", vec![Leaf::var("x")])));
        bb.handle_task(ask_g);
        assert!(rx.try_recv().is_err(), "the g entry must not see f terms");
    }

    // --- timed behaviour (over a virtual clock) ---

    use crate::time::ManualTimeSource;

    // A blackboard over a controllable clock, returned with a handle to advance it.
    fn timed_blackboard() -> (Blackboard<Store, SuspensionBucket>, Arc<ManualTimeSource>) {
        let source = Arc::new(ManualTimeSource::new());
        let bb = Blackboard::with_time(Arc::clone(&source) as Arc<dyn TimeSource>);
        (bb, source)
    }

    // A task whose deadline is `ms` on the virtual timeline (which starts at 0).
    fn timed_task(
        action: Action,
        ms: u64,
    ) -> (Task, oneshot::Receiver<Result<Media, CoordinationError>>) {
        Task::timed(action, Some(Instant::from_millis(ms)))
    }

    #[test]
    fn tell_timed_should_expire_after_its_lifetime() {
        let (bb, clock) = timed_blackboard();

        let (task, _rx) = timed_task(Action::tell("token".into()), 100);
        bb.handle_task(task);

        // Present before its deadline.
        let (task, mut rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(task);
        assert_eq!(recv_ok(&mut rx), Some("token".into()));

        // After its deadline, the expiry timer removes it.
        clock.advance(100);
        let (task, mut rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(task);
        assert!(rx.try_recv().is_err(), "the term must be gone after expiry");
    }

    #[test]
    fn expiry_should_wake_a_suspended_nask() {
        let (bb, clock) = timed_blackboard();

        // token present, so a nask suspends.
        let (task, _rx) = timed_task(Action::tell("token".into()), 100);
        bb.handle_task(task);
        let (nask, mut nask_rx) = Task::new(Action::nask("token".into()));
        bb.handle_task(nask);
        assert!(nask_rx.try_recv().is_err(), "nask suspends while token is present");

        // Expiry removes token → the nask is woken.
        clock.advance(100);
        assert_eq!(recv_ok(&mut nask_rx), Some("token".into()));
    }

    #[test]
    fn timed_ask_should_time_out_when_unmatched() {
        let (bb, clock) = timed_blackboard();

        let (ask, mut rx) = timed_task(Action::ask("token".into()), 50);
        bb.handle_task(ask);
        assert!(rx.try_recv().is_err(), "ask suspends while absent");

        clock.advance(50);
        assert!(
            matches!(rx.try_recv(), Ok(Err(CoordinationError::Timeout(_)))),
            "the ask must fail with Timeout at its deadline"
        );
    }

    #[test]
    fn a_timed_get_woken_before_its_timeout_should_not_lose_the_token() {
        let (bb, clock) = timed_blackboard();

        // A timed get suspends, then a tell wakes it before the timeout.
        let (get, mut get_rx) = timed_task(Action::get("token".into()), 100);
        bb.handle_task(get);
        let (tell, _t) = Task::new(Action::tell("token".into()));
        bb.handle_task(tell);
        assert_eq!(recv_ok(&mut get_rx), Some("token".into()), "the get is served");

        // The timeout fires later but finds nothing parked — a harmless no-op, and
        // the token was consumed by the get (not left in the store).
        clock.advance(100);
        let (ask, mut ask_rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(ask);
        assert!(ask_rx.try_recv().is_err(), "the token was consumed, not lost or duplicated");
    }

    #[test]
    fn a_get_should_cancel_expiry_so_an_immortal_survives() {
        let (bb, clock) = timed_blackboard();

        // One timed and one immortal occurrence of the same term.
        let (timed, _a) = timed_task(Action::tell("token".into()), 100);
        bb.handle_task(timed);
        let (immortal, _b) = Task::new(Action::tell("token".into()));
        bb.handle_task(immortal);

        // A get consumes the perishable one; the expiry must then not remove the
        // immortal one.
        let (get, mut get_rx) = Task::new(Action::get("token".into()));
        bb.handle_task(get);
        assert_eq!(recv_ok(&mut get_rx), Some("token".into()));

        clock.advance(100);
        let (ask, mut ask_rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(ask);
        assert_eq!(recv_ok(&mut ask_rx), Some("token".into()), "the immortal survives");
    }

    // --- multiplicity (Dense BachT) ---

    // Tell `count` occurrences of `token` in one dense tell.
    fn tell_n(bb: &Blackboard<Store, SuspensionBucket>, count: u32) {
        let (task, _rx) = Task::new(Action::tell("token".into()).dense(count));
        bb.handle_task(task);
    }

    #[test]
    fn dense_ask_should_suspend_until_the_count_reaches_m() {
        let bb = blackboard();

        let (ask, mut ask_rx) = Task::new(Action::ask("token".into()).dense(3));
        bb.handle_task(ask);
        assert!(ask_rx.try_recv().is_err(), "ask[3] suspends while fewer than 3 present");

        tell_n(&bb, 2);
        assert!(ask_rx.try_recv().is_err(), "still fewer than 3");
        tell_n(&bb, 1); // now 3
        assert_eq!(recv_ok(&mut ask_rx), Some("token".into()));
    }

    #[test]
    fn dense_get_should_consume_m_atomically_when_woken() {
        let bb = blackboard();

        let (get, mut get_rx) = Task::new(Action::get("token".into()).dense(3));
        bb.handle_task(get);
        assert!(get_rx.try_recv().is_err(), "get[3] suspends below 3");

        tell_n(&bb, 3); // exactly 3 → the get consumes all of them
        assert_eq!(recv_ok(&mut get_rx), Some("token".into()));

        // All three were consumed: an ask now suspends.
        let (ask, mut ask_rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(ask);
        assert!(ask_rx.try_recv().is_err(), "the 3 occurrences were consumed atomically");
    }

    #[test]
    fn dense_get_should_reject_when_fewer_than_m_present() {
        let bb = blackboard();
        tell_n(&bb, 2);

        let (get, mut get_rx) = Task::new(Action::get("token".into()).dense(3));
        bb.handle_task(get);
        assert!(get_rx.try_recv().is_err(), "get[3] suspends with only 2 present");

        // The 2 are untouched: a get[2] still succeeds.
        let (get2, mut get2_rx) = Task::new(Action::get("token".into()).dense(2));
        bb.handle_task(get2);
        assert_eq!(recv_ok(&mut get2_rx), Some("token".into()));
    }

    #[test]
    fn dense_nask_should_hold_until_the_count_drops_below_m() {
        let bb = blackboard();
        tell_n(&bb, 3);

        // nask(token[3]) with 3 present → suspends (not fewer than 3).
        let (nask, mut nask_rx) = Task::new(Action::nask("token".into()).dense(3));
        bb.handle_task(nask);
        assert!(nask_rx.try_recv().is_err(), "nask[3] holds while 3 are present");

        // A get drops the count to 2 → the nask is woken.
        let (get, _g) = Task::new(Action::get("token".into()));
        bb.handle_task(get);
        assert_eq!(recv_ok(&mut nask_rx), Some("token".into()));
    }

    #[test]
    fn dense_nask_should_succeed_at_once_below_m() {
        let bb = blackboard();
        tell_n(&bb, 2);
        // Fewer than 3 present → nask(token[3]) succeeds immediately.
        let (nask, mut rx) = Task::new(Action::nask("token".into()).dense(3));
        bb.handle_task(nask);
        assert_eq!(recv_ok(&mut rx), Some("token".into()));
    }

    #[test]
    fn a_dense_ask_should_bind_its_template_from_the_matched_key() {
        use cbach_core::model::term::Leaf;
        let bb = blackboard();

        // Two keys; only item(b) reaches 3, so ask(item(?x)[3]) binds ?x to b.
        let item = |v: &str| Media::new("item", vec![Leaf::atom(v)]);
        for _ in 0..2 {
            let (t, _r) = Task::new(Action::tell(item("a")));
            bb.handle_task(t);
        }
        for _ in 0..3 {
            let (t, _r) = Task::new(Action::tell(item("b")));
            bb.handle_task(t);
        }

        let template = Media::new("item", vec![Leaf::var("x")]);
        let (ask, mut rx) = Task::new(Action::ask(template).dense(3));
        bb.handle_task(ask);
        assert_eq!(recv_ok(&mut rx), Some(item("b")), "bound to the key with ≥ 3");
    }

    #[test]
    fn a_tell_should_serve_several_dense_gets_as_the_count_is_drawn_down() {
        let bb = blackboard();

        // Two gets waiting: one needs 2, one needs 3.
        let (g2, mut g2_rx) = Task::new(Action::get("token".into()).dense(2));
        bb.handle_task(g2);
        let (g3, mut g3_rx) = Task::new(Action::get("token".into()).dense(3));
        bb.handle_task(g3);

        // Tell 5 at once: both gets can be served (2 + 3 = 5).
        tell_n(&bb, 5);
        assert_eq!(recv_ok(&mut g2_rx), Some("token".into()));
        assert_eq!(recv_ok(&mut g3_rx), Some("token".into()));

        // Nothing left.
        let (ask, mut ask_rx) = Task::new(Action::ask("token".into()));
        bb.handle_task(ask);
        assert!(ask_rx.try_recv().is_err(), "all 5 were drawn down by the two gets");
    }

    #[test]
    fn a_timed_dense_get_should_time_out_consuming_nothing() {
        let (bb, clock) = timed_blackboard();
        tell_n(&bb, 2);

        // get{50ms}(token[3]) with only 2 present → suspends, then times out.
        let (get, mut rx) = timed_task(Action::get("token".into()).dense(3), 50);
        bb.handle_task(get);
        assert!(rx.try_recv().is_err());

        clock.advance(50);
        assert!(matches!(rx.try_recv(), Ok(Err(CoordinationError::Timeout(_)))));

        // The 2 present were never touched.
        let (ask, mut ask_rx) = Task::new(Action::ask("token".into()).dense(2));
        bb.handle_task(ask);
        assert_eq!(recv_ok(&mut ask_rx), Some("token".into()), "nothing was consumed");
    }
}
