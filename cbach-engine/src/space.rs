//! # Space Module
//!
//! The set of blackboards a single service hosts, and the routing of a task to
//! the one its action names.
//!
//! A primitive may carry a **location** — the id of its target blackboard
//! (`tell(t)@zone_a`). Without one it targets the service's [`DEFAULT`] blackboard.
//! The space resolves that id to a blackboard and delegates the task to it, so a
//! blackboard remains a first-class object rather than a prefix of a routing key:
//! per-blackboard behaviour (rules, virtuality, lifetime, policy) has somewhere to
//! live.
//!
//! ## Reference creates
//!
//! A blackboard is created on first reference. This is forced, not merely
//! convenient: an `ask` on an unknown blackboard must *suspend* — Bach has no
//! "unknown blackboard" failure — and suspending means parking the request in a
//! bucket, which means the blackboard must exist.
//!
//! ## Registry
//!
//! The space keeps a special blackboard, [`REGISTRY`], holding one `blackboard(Id)`
//! term per hosted blackboard, so discovery needs no new mechanism:
//! `ask(blackboard(?x))@registry`. The in-memory map is authoritative for
//! existence; the registry blackboard is a *reflection* of it.
//!
//! ## Locking
//!
//! The map is an `RwLock`, read on every task and written only when a blackboard is
//! born. The map lock is **never held across a `handle_task`**: the blackboard's
//! `Arc` is cloned, the guard released, and only then is the task delegated. That
//! discipline is what will keep cross-blackboard rules (a rule holding one
//! blackboard's entry lock while acting on another) free of lock-order deadlock.
//!
//! ## Example
//!
//! ```rust
//! use std::sync::Arc;
//! use cbach_engine::space::{Space, DefaultBlackboardFactory};
//! use cbach_engine::handler::TaskHandler;
//! use cbach_engine::model::task::Task;
//! use cbach_engine::time::TokioTimeSource;
//! use cbach_core::model::{action::Action, term::Leaf};
//!
//! let space = Space::new(DefaultBlackboardFactory::new(Arc::new(TokioTimeSource::new())));
//! let (task, _rx) = Task::new(Action::tell_at("token".into(), Leaf::atom("zone_a")));
//! space.handle_task(task); // creates `zone_a` on first reference, then tells
//! ```

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use mockall::automock;

use cbach_core::model::{
    action::Action,
    coordination_error::CoordinationError,
    media::Media,
    term::Leaf,
};

use crate::blackboard::{bucket::SuspensionBucket, store::Store, Blackboard};
use crate::handler::TaskHandler;
use crate::model::task::Task;
use crate::time::TimeSource;

/// The identifier of a blackboard: the name of the atom that denotes it.
pub type BbId = Box<str>;

/// The blackboard an action targets when it carries no location.
pub const DEFAULT: &str = "default";

/// The blackboard listing the blackboards this service hosts.
pub const REGISTRY: &str = "registry";

/// The functor of a registry entry: `blackboard(Id)`.
pub const BLACKBOARD: &str = "blackboard";

/// A shared blackboard, behind the dispatch contract rather than a concrete type,
/// so a space may hold a mix of local blackboards and (later) virtual ones.
pub type SharedBlackboard = Arc<dyn TaskHandler + Send + Sync>;

/// Builds the blackboard a [`Space`] creates when an id is first referenced.
///
/// The space depends on this rather than on a concrete blackboard so that its
/// routing and creation logic can be tested against mocked blackboards.
#[automock]
pub trait BlackboardFactory: Send + Sync {
    /// Build the blackboard to host under `id`.
    fn create(&self, id: &str) -> SharedBlackboard;
}

/// The production factory: every blackboard is an in-memory [`Blackboard`] over a
/// shared [`TimeSource`], so every blackboard's expiry and timeout timers run on
/// the same clock as the engine.
pub struct DefaultBlackboardFactory {
    time: Arc<dyn TimeSource>,
}

impl DefaultBlackboardFactory {
    /// A factory that builds blackboards over `time`.
    pub fn new(time: Arc<dyn TimeSource>) -> Self {
        Self { time }
    }
}

impl BlackboardFactory for DefaultBlackboardFactory {
    fn create(&self, _id: &str) -> SharedBlackboard {
        Arc::new(Blackboard::<Store, SuspensionBucket>::with_time(Arc::clone(&self.time)))
    }
}

/// The blackboards of one service, addressed by id.
///
/// See the [module docs](self) for the creation rule, the registry, and the lock
/// discipline.
pub struct Space<F>
where
    F: BlackboardFactory,
{
    blackboards: RwLock<HashMap<BbId, SharedBlackboard>>,
    factory: F,
}

impl<F> Space<F>
where
    F: BlackboardFactory,
{
    /// Build a space holding just the default and the registry blackboards, the
    /// registry listing them both (so enumeration is total: the registry lists
    /// itself).
    pub fn new(factory: F) -> Self {
        let space = Self { blackboards: RwLock::new(HashMap::new()), factory };
        space.resolve_or_create(REGISTRY);
        space.resolve_or_create(DEFAULT);
        space
    }

    /// The blackboard hosted under `id`, created (and registered) on first reference.
    fn resolve_or_create(&self, id: &str) -> SharedBlackboard {
        // The common case: the blackboard exists, so a read lock suffices and tasks
        // on other blackboards are not serialised behind it.
        if let Some(blackboard) = self.blackboards.read().unwrap().get(id) {
            return Arc::clone(blackboard);
        }

        let (blackboard, created) = self.insert_if_absent(id);

        // Registered only after the write guard is released: telling into the
        // registry is itself a `handle_task`, and holding the map lock across one
        // is the lock-order inversion that would deadlock against a rule acting
        // from one blackboard onto another.
        if created {
            self.register(id);
        }
        blackboard
    }

    // Insert the blackboard for `id` under the write lock, returning it and whether
    // *this* call is the one that created it.
    //
    // `RwLock` has no upgrade, so the caller's read guard is dropped before this
    // takes the write guard, and another thread may have inserted `id` in that gap
    // — hence the double check. Only the caller that actually inserted may register
    // the id: the store is a multiset, so a second `tell` of `blackboard(id)` would
    // be an observable duplicate.
    fn insert_if_absent(&self, id: &str) -> (SharedBlackboard, bool) {
        let mut blackboards = self.blackboards.write().unwrap();
        match blackboards.get(id) {
            Some(blackboard) => (Arc::clone(blackboard), false),
            None => {
                let blackboard = self.factory.create(id);
                blackboards.insert(BbId::from(id), Arc::clone(&blackboard));
                (blackboard, true)
            }
        }
    }

    // Reflect a newly created blackboard into the registry: `tell(blackboard(id))`.
    // Fire-and-forget: `tell` never suspends, and the space has no caller to answer.
    fn register(&self, id: &str) {
        let entry = Media::new(BLACKBOARD, vec![Leaf::atom(id)]);
        let (task, _rx) = Task::new(Action::tell(entry));
        // Resolved directly, not through `resolve_or_create`, so that registering
        // the registry itself cannot recurse.
        if let Some(registry) = self.blackboards.read().unwrap().get(REGISTRY) {
            registry.handle_task(task);
        }
    }

    // The id an action targets: its location, or the default blackboard.
    fn target_of(action: &Action) -> Result<BbId, CoordinationError> {
        match &action.location {
            None => Ok(BbId::from(DEFAULT)),
            Some(Leaf::Atom(id)) => Ok(id.clone()),
            // A location is consumed, never produced: no primitive can bind it, so
            // one still open here can never become ground. The evaluator rejects
            // this earlier; the space refuses it too, for a caller that bypasses it.
            Some(Leaf::Var(name)) => Err(CoordinationError::UnboundLocation(format!(
                "?{name} in {action}: a location cannot be bound by the primitive that carries it"
            ))),
        }
    }
}

impl<F> TaskHandler for Space<F>
where
    F: BlackboardFactory,
{
    fn handle_task(&self, task: Task) {
        let id = match Self::target_of(&task.action) {
            Ok(id) => id,
            Err(error) => {
                let _ = task.res_chanel.send(Err(error));
                return;
            }
        };
        // Resolve, release the map lock, and only then delegate.
        self.resolve_or_create(&id).handle_task(task);
    }
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handler::MockTaskHandler;
    use cbach_core::model::term::Leaf;
    use tokio::sync::oneshot::Receiver;

    // A space over blackboards that answer every task by echoing its media, and a
    // counter-free way to see which id each blackboard was created for: the factory
    // records the ids it was asked to build.
    fn echoing_factory() -> MockBlackboardFactory {
        let mut factory = MockBlackboardFactory::new();
        factory.expect_create().returning(|_id| {
            let mut blackboard = MockTaskHandler::new();
            blackboard.expect_handle_task().returning(|task: Task| {
                let _ = task.res_chanel.send(Ok(task.action.media));
            });
            Arc::new(blackboard)
        });
        factory
    }

    // The media a resolved task answered with, if it answered at once.
    fn answered(rx: &mut Receiver<Result<Media, CoordinationError>>) -> Option<Media> {
        match rx.try_recv() {
            Ok(Ok(media)) => Some(media),
            _ => None,
        }
    }

    fn real_space() -> Space<DefaultBlackboardFactory> {
        Space::new(DefaultBlackboardFactory::new(Arc::new(crate::time::ManualTimeSource::new())))
    }

    // --- routing ---

    #[test]
    fn space_should_route_an_unlocated_action_to_the_default_blackboard() {
        let space = real_space();

        let (task, _rx) = Task::new(Action::tell("token".into()));
        space.handle_task(task);

        // Read it back through the default blackboard, named explicitly this time.
        let (task, mut rx) = Task::new(Action::ask_at("token".into(), Leaf::atom(DEFAULT)));
        space.handle_task(task);
        assert_eq!(answered(&mut rx), Some("token".into()));
    }

    #[test]
    fn space_should_route_a_located_action_to_its_named_blackboard() {
        let space = real_space();

        let (task, _rx) = Task::new(Action::tell_at("token".into(), Leaf::atom("zone_a")));
        space.handle_task(task);

        let (task, mut rx) = Task::new(Action::ask_at("token".into(), Leaf::atom("zone_a")));
        space.handle_task(task);
        assert_eq!(answered(&mut rx), Some("token".into()));
    }

    #[test]
    fn space_should_isolate_terms_between_blackboards() {
        let space = real_space();

        let (task, _rx) = Task::new(Action::tell_at("token".into(), Leaf::atom("zone_a")));
        space.handle_task(task);

        // The same term asked on another blackboard must suspend: the spaces are
        // disjoint. This is the property the whole step exists for.
        let (task, mut rx) = Task::new(Action::ask_at("token".into(), Leaf::atom("zone_b")));
        space.handle_task(task);
        assert!(rx.try_recv().is_err(), "zone_b must not see zone_a's term");

        // And the default blackboard is just another blackboard.
        let (task, mut rx) = Task::new(Action::ask("token".into()));
        space.handle_task(task);
        assert!(rx.try_recv().is_err(), "the default must not see zone_a's term");
    }

    #[test]
    fn space_should_reject_an_unbound_location() {
        let space = real_space();
        let (task, mut rx) = Task::new(Action::tell_at("token".into(), Leaf::var("bb")));
        space.handle_task(task);
        assert!(matches!(
            rx.try_recv(),
            Ok(Err(CoordinationError::UnboundLocation(_)))
        ));
    }

    // --- creation ---

    #[test]
    fn space_should_create_a_blackboard_on_first_reference() {
        let space = Space::new(echoing_factory());
        assert!(!space.blackboards.read().unwrap().contains_key("zone_a"));

        let (task, _rx) = Task::new(Action::tell_at("token".into(), Leaf::atom("zone_a")));
        space.handle_task(task);

        assert!(space.blackboards.read().unwrap().contains_key("zone_a"));
    }

    #[test]
    fn space_should_create_a_blackboard_even_for_a_nask() {
        // "Reference creates": a nask needs no state, yet still names a blackboard.
        let space = Space::new(echoing_factory());
        let (task, _rx) = Task::new(Action::nask_at("token".into(), Leaf::atom("ghost")));
        space.handle_task(task);
        assert!(space.blackboards.read().unwrap().contains_key("ghost"));
    }

    #[test]
    fn space_should_not_create_a_second_blackboard_for_a_known_id() {
        let mut factory = MockBlackboardFactory::new();
        // The heart of the assertion: `create` is called exactly once for `zone_a`,
        // however many actions target it.
        factory.expect_create().times(3).returning(|_id| {
            let mut blackboard = MockTaskHandler::new();
            blackboard.expect_handle_task().returning(|task: Task| {
                let _ = task.res_chanel.send(Ok(task.action.media));
            });
            Arc::new(blackboard)
        });
        // 3 = registry + default (at construction) + zone_a (on first reference).
        let space = Space::new(factory);

        for _ in 0..5 {
            let (task, _rx) = Task::new(Action::tell_at("t".into(), Leaf::atom("zone_a")));
            space.handle_task(task);
        }
        assert_eq!(space.blackboards.read().unwrap().len(), 3);
    }

    #[test]
    fn insert_if_absent_should_report_only_the_first_call_as_the_creator() {
        // The second call stands in for a thread that lost the race between
        // dropping the read guard and taking the write guard: it must find the
        // blackboard already there and report `false`, so it does not register the
        // id a second time in the registry's multiset.
        let space = real_space();

        let (first, created) = space.insert_if_absent("zone_a");
        assert!(created, "the first caller creates the blackboard");

        let (second, created) = space.insert_if_absent("zone_a");
        assert!(!created, "a caller that loses the race must not create a second one");
        assert!(Arc::ptr_eq(&first, &second), "both callers get the same blackboard");
    }

    #[test]
    fn space_should_start_with_only_the_default_and_the_registry() {
        let space = real_space();
        let blackboards = space.blackboards.read().unwrap();
        assert_eq!(blackboards.len(), 2);
        assert!(blackboards.contains_key(DEFAULT));
        assert!(blackboards.contains_key(REGISTRY));
    }

    // --- registry ---

    // Ask the registry whether it lists `id`, without suspending on a miss: a
    // `nask` answers at once when absent, an `ask` answers at once when present.
    fn registry_lists(space: &Space<DefaultBlackboardFactory>, id: &str) -> bool {
        let entry = Media::new(BLACKBOARD, vec![Leaf::atom(id)]);
        let (task, mut rx) = Task::new(Action::ask_at(entry, Leaf::atom(REGISTRY)));
        space.handle_task(task);
        rx.try_recv().is_ok()
    }

    #[test]
    fn registry_should_list_the_default_and_itself_at_startup() {
        let space = real_space();
        assert!(registry_lists(&space, DEFAULT));
        assert!(registry_lists(&space, REGISTRY));
    }

    #[test]
    fn registry_should_list_a_blackboard_after_its_creation() {
        let space = real_space();
        assert!(!registry_lists(&space, "zone_a"));

        let (task, _rx) = Task::new(Action::tell_at("token".into(), Leaf::atom("zone_a")));
        space.handle_task(task);

        assert!(registry_lists(&space, "zone_a"));
    }

    #[test]
    fn registry_should_not_list_a_blackboard_twice() {
        let space = real_space();
        for _ in 0..3 {
            let (task, _rx) = Task::new(Action::tell_at("t".into(), Leaf::atom("zone_a")));
            space.handle_task(task);
        }

        // The store is a multiset: were the id registered once per reference, a
        // second `get` would also succeed.
        let entry = Media::new(BLACKBOARD, vec![Leaf::atom("zone_a")]);
        let (task, mut rx) = Task::new(Action::get_at(entry.clone(), Leaf::atom(REGISTRY)));
        space.handle_task(task);
        assert!(rx.try_recv().is_ok(), "the registry must list zone_a");

        let (task, mut rx) = Task::new(Action::get_at(entry, Leaf::atom(REGISTRY)));
        space.handle_task(task);
        assert!(rx.try_recv().is_err(), "zone_a must be registered exactly once");
    }

    #[test]
    fn registry_should_be_discoverable_through_an_ordinary_primitive() {
        // Discovery needs no new mechanism: `ask(blackboard(?x))@registry` binds ?x.
        let space = real_space();
        let (task, _rx) = Task::new(Action::tell_at("t".into(), Leaf::atom("zone_a")));
        space.handle_task(task);

        let template = Media::new(BLACKBOARD, vec![Leaf::var("x")]);
        let (task, mut rx) = Task::new(Action::ask_at(template, Leaf::atom(REGISTRY)));
        space.handle_task(task);
        assert!(matches!(rx.try_recv(), Ok(Ok(_))), "an open template must match a listing");
    }

    // --- concurrency ---

    #[test]
    fn space_should_create_each_blackboard_once_under_concurrent_first_reference() {
        use std::thread;

        let space = Arc::new(real_space());
        // Many threads race to be the first to reference `zone_a`. Exactly one may
        // insert it, and exactly one may register it.
        let threads: Vec<_> = (0..16)
            .map(|_| {
                let space = Arc::clone(&space);
                thread::spawn(move || {
                    let (task, _rx) =
                        Task::new(Action::tell_at("t".into(), Leaf::atom("zone_a")));
                    space.handle_task(task);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }

        // registry + default + zone_a, and zone_a listed exactly once.
        assert_eq!(space.blackboards.read().unwrap().len(), 3);
        let entry = Media::new(BLACKBOARD, vec![Leaf::atom("zone_a")]);
        let (task, mut rx) = Task::new(Action::get_at(entry.clone(), Leaf::atom(REGISTRY)));
        space.handle_task(task);
        assert!(rx.try_recv().is_ok());
        let (task, mut rx) = Task::new(Action::get_at(entry, Leaf::atom(REGISTRY)));
        space.handle_task(task);
        assert!(rx.try_recv().is_err(), "zone_a must be registered exactly once");
    }

    // --- target_of ---

    #[test]
    fn target_of_should_default_when_no_location_is_set() {
        let target = Space::<DefaultBlackboardFactory>::target_of(&Action::tell("t".into()));
        assert_eq!(target, Ok(BbId::from(DEFAULT)));
    }

    #[test]
    fn target_of_should_return_the_named_blackboard() {
        let action = Action::tell_at("t".into(), Leaf::atom("zone_a"));
        let target = Space::<DefaultBlackboardFactory>::target_of(&action);
        assert_eq!(target, Ok(BbId::from("zone_a")));
    }
}
