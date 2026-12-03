use crate::commands::CommandQueue;
use crate::entity::EntityAllocator;
use crate::query::{QueryBorrow, QueryData, QueryFilter};
use crate::{Bundle, Commands, Component, Entity, Events, SparseSet};
use std::any::{Any, TypeId, type_name};
use std::cell::{Ref, RefCell, RefMut};
use std::collections::{HashMap, HashSet};

/// Shared borrow of a resource.
pub type Res<'w, T> = Ref<'w, T>;
/// Exclusive borrow of a resource.
pub type ResMut<'w, T> = RefMut<'w, T>;

/// Type-erased view of a component storage.
pub(crate) trait ErasedStorage: Any {
    fn remove_entity(&mut self, e: Entity);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Component> ErasedStorage for RefCell<SparseSet<T>> {
    fn remove_entity(&mut self, e: Entity) {
        self.get_mut().remove(e);
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cold]
#[track_caller]
pub(crate) fn borrow_conflict<T>(what: &str, mutable: bool) -> ! {
    let held = if mutable {
        "already borrowed"
    } else {
        "already mutably borrowed"
    };
    panic!(
        "termarc-ecs borrow conflict: cannot {} {what} `{}` because it is {held}. \
         Drop the other query/borrow first, or restructure the system.",
        if mutable { "mutably borrow" } else { "borrow" },
        type_name::<T>()
    )
}

/// The container of all entities, components and resources.
#[derive(Default)]
pub struct World {
    entities: RefCell<EntityAllocator>,
    storages: HashMap<TypeId, Box<dyn ErasedStorage>>,
    resources: HashMap<TypeId, Box<dyn Any>>,
    pub(crate) commands: CommandQueue,
    event_types: HashSet<TypeId>,
    event_updaters: Vec<fn(&mut World)>,
}

impl World {
    /// Empty world.
    pub fn new() -> Self {
        Self::default()
    }

    // ---------------------------------------------------------------- entities

    /// Spawn an entity with the components in `bundle` (a tuple, e.g. `(Pos(0), Vel(1))`).
    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        let e = self.entities.get_mut().alloc();
        bundle.insert_into(self, e);
        e
    }

    /// Reserve an entity id without `&mut World`. The entity is alive (with no components)
    /// immediately. Used by [`Commands::spawn`].
    pub fn reserve_entity(&self) -> Entity {
        self.entities.borrow_mut().alloc()
    }

    /// Despawn `e` and drop all its components. Returns false if it was not alive.
    pub fn despawn(&mut self, e: Entity) -> bool {
        if !self.entities.get_mut().free(e) {
            return false;
        }
        for s in self.storages.values_mut() {
            s.remove_entity(e);
        }
        true
    }

    /// Whether `e` is alive.
    pub fn is_alive(&self, e: Entity) -> bool {
        self.entities.borrow().is_alive(e)
    }

    /// Number of alive entities.
    pub fn len(&self) -> usize {
        self.entities.borrow().len()
    }

    /// Whether there are no alive entities.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Snapshot of all alive entities.
    pub fn entities(&self) -> Vec<Entity> {
        self.entities.borrow().alive_entities()
    }

    /// Despawn every entity (resources are kept).
    pub fn clear_entities(&mut self) {
        for e in self.entities() {
            self.despawn(e);
        }
    }

    // -------------------------------------------------------------- components

    fn storage<T: Component>(&self) -> Option<&RefCell<SparseSet<T>>> {
        self.storages
            .get(&TypeId::of::<T>())
            .map(|s| s.as_any().downcast_ref().expect("storage type mismatch"))
    }

    fn storage_mut<T: Component>(&mut self) -> &mut SparseSet<T> {
        self.storages
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(RefCell::new(SparseSet::<T>::new())))
            .as_any_mut()
            .downcast_mut::<RefCell<SparseSet<T>>>()
            .expect("storage type mismatch")
            .get_mut()
    }

    pub(crate) fn borrow_storage<T: Component>(&self) -> Option<Ref<'_, SparseSet<T>>> {
        self.storage::<T>().map(|c| {
            c.try_borrow()
                .unwrap_or_else(|_| borrow_conflict::<T>("component", false))
        })
    }

    pub(crate) fn borrow_storage_mut<T: Component>(&self) -> Option<RefMut<'_, SparseSet<T>>> {
        self.storage::<T>().map(|c| {
            c.try_borrow_mut()
                .unwrap_or_else(|_| borrow_conflict::<T>("component", true))
        })
    }

    /// Add every component in `bundle` to `e` (replacing existing ones). False if `e` is dead.
    pub fn insert<B: Bundle>(&mut self, e: Entity, bundle: B) -> bool {
        if !self.is_alive(e) {
            return false;
        }
        bundle.insert_into(self, e);
        true
    }

    /// Add a single component to `e`, returning the previous value. `None` also if `e` is dead.
    pub fn insert_one<T: Component>(&mut self, e: Entity, component: T) -> Option<T> {
        if !self.is_alive(e) {
            return None;
        }
        self.storage_mut::<T>().insert(e, component)
    }

    /// Remove and return `e`'s `T`.
    pub fn remove<T: Component>(&mut self, e: Entity) -> Option<T> {
        if !self.is_alive(e) {
            return None;
        }
        self.storages.get(&TypeId::of::<T>())?;
        self.storage_mut::<T>().remove(e)
    }

    /// Whether `e` has a `T`.
    pub fn has<T: Component>(&self, e: Entity) -> bool {
        self.borrow_storage::<T>().is_some_and(|s| s.contains(e))
    }

    /// Shared borrow of `e`'s `T`.
    pub fn get<T: Component>(&self, e: Entity) -> Option<Ref<'_, T>> {
        Ref::filter_map(self.borrow_storage::<T>()?, |s| s.get(e)).ok()
    }

    /// Exclusive borrow of `e`'s `T`.
    pub fn get_mut<T: Component>(&self, e: Entity) -> Option<RefMut<'_, T>> {
        RefMut::filter_map(self.borrow_storage_mut::<T>()?, |s| s.get_mut(e)).ok()
    }

    /// Number of entities with a `T`.
    pub fn count<T: Component>(&self) -> usize {
        self.borrow_storage::<T>().map_or(0, |s| s.len())
    }

    /// Start a query. Call `.iter()` on the result to iterate, `.get(e)` for one entity, or
    /// `.with::<T>()` / `.without::<T>()` to filter.
    ///
    /// Panics if `Q` conflicts with itself or with a borrow that is currently held
    /// (e.g. `(&mut A, &A)`).
    pub fn query<Q: QueryData>(&self) -> QueryBorrow<'_, Q, ()> {
        QueryBorrow::new(self)
    }

    /// Start a query with an explicit filter type, e.g. `query_filtered::<&A, Without<B>>()`.
    pub fn query_filtered<Q: QueryData, F: QueryFilter>(&self) -> QueryBorrow<'_, Q, F> {
        QueryBorrow::new(self)
    }

    // --------------------------------------------------------------- resources

    /// Insert (or replace) a resource.
    pub fn insert_resource<R: Component>(&mut self, value: R) {
        self.resources
            .insert(TypeId::of::<R>(), Box::new(RefCell::new(value)));
    }

    /// Remove and return a resource.
    pub fn remove_resource<R: Component>(&mut self) -> Option<R> {
        let b = self.resources.remove(&TypeId::of::<R>())?;
        Some(
            b.downcast::<RefCell<R>>()
                .expect("resource type mismatch")
                .into_inner(),
        )
    }

    /// Whether a resource exists.
    pub fn contains_resource<R: Component>(&self) -> bool {
        self.resources.contains_key(&TypeId::of::<R>())
    }

    fn resource_cell<R: Component>(&self) -> Option<&RefCell<R>> {
        self.resources
            .get(&TypeId::of::<R>())
            .map(|b| b.downcast_ref().expect("resource type mismatch"))
    }

    /// Shared borrow of a resource, if present.
    pub fn get_resource<R: Component>(&self) -> Option<Res<'_, R>> {
        self.resource_cell::<R>().map(|c| {
            c.try_borrow()
                .unwrap_or_else(|_| borrow_conflict::<R>("resource", false))
        })
    }

    /// Exclusive borrow of a resource, if present.
    pub fn get_resource_mut<R: Component>(&self) -> Option<ResMut<'_, R>> {
        self.resource_cell::<R>().map(|c| {
            c.try_borrow_mut()
                .unwrap_or_else(|_| borrow_conflict::<R>("resource", true))
        })
    }

    /// Shared borrow of a resource. Panics if missing.
    #[track_caller]
    pub fn resource<R: Component>(&self) -> Res<'_, R> {
        self.get_resource()
            .unwrap_or_else(|| missing_resource::<R>())
    }

    /// Exclusive borrow of a resource. Panics if missing.
    #[track_caller]
    pub fn resource_mut<R: Component>(&self) -> ResMut<'_, R> {
        self.get_resource_mut()
            .unwrap_or_else(|| missing_resource::<R>())
    }

    /// Get a resource, inserting `f()` first if missing.
    pub fn resource_or_insert_with<R: Component>(
        &mut self,
        f: impl FnOnce() -> R,
    ) -> ResMut<'_, R> {
        if !self.contains_resource::<R>() {
            self.insert_resource(f());
        }
        self.resource_mut()
    }

    // ------------------------------------------------------------------ events

    /// Register event type `T` (inserts an [`Events<T>`] resource). Idempotent.
    pub fn add_event<T: Component>(&mut self) {
        if self.event_types.insert(TypeId::of::<T>()) {
            self.insert_resource(Events::<T>::default());
            self.event_updaters
                .push(|w| w.resource_mut::<Events<T>>().update());
        }
    }

    /// Send an event. Panics if `T` was not registered with [`World::add_event`].
    #[track_caller]
    pub fn send_event<T: Component>(&self, event: T) {
        match self.get_resource_mut::<Events<T>>() {
            Some(mut ev) => ev.send(event),
            None => panic!(
                "event type `{}` is not registered; call add_event::<T>() first",
                type_name::<T>()
            ),
        }
    }

    /// Advance all registered event queues by one frame (drops events older than two frames).
    pub fn update_events(&mut self) {
        for f in self.event_updaters.clone() {
            f(self);
        }
    }

    // ---------------------------------------------------------------- commands

    /// A deferred-command handle; queued commands run on [`World::flush_commands`].
    pub fn commands(&self) -> Commands<'_> {
        Commands::new(self)
    }

    /// Apply all queued commands, in order (including ones queued by commands).
    pub fn flush_commands(&mut self) {
        loop {
            let queue = self.commands.take();
            if queue.is_empty() {
                break;
            }
            for cmd in queue {
                cmd(self);
            }
        }
    }
}

#[cold]
#[track_caller]
fn missing_resource<R>() -> ! {
    panic!(
        "resource `{}` does not exist; insert it first",
        type_name::<R>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct Score(u32);

    #[test]
    fn resource_lifecycle() {
        let mut w = World::new();
        assert!(w.get_resource::<Score>().is_none());
        w.insert_resource(Score(1));
        w.resource_mut::<Score>().0 += 1;
        assert_eq!(*w.resource::<Score>(), Score(2));
        {
            let _a = w.resource::<Score>();
            let _b = w.resource::<Score>(); // two shared borrows ok
        }
        assert_eq!(w.remove_resource::<Score>(), Some(Score(2)));
        assert!(!w.contains_resource::<Score>());
        assert_eq!(w.resource_or_insert_with(|| Score(9)).0, 9);
    }

    #[test]
    #[should_panic(expected = "does not exist")]
    fn missing_resource_panics() {
        World::new().resource::<Score>();
    }

    #[test]
    #[should_panic(expected = "borrow conflict")]
    fn resource_conflict_panics() {
        let mut w = World::new();
        w.insert_resource(Score(0));
        let _a = w.resource_mut::<Score>();
        let _b = w.resource::<Score>();
    }

    #[test]
    fn get_and_get_mut() {
        let mut w = World::new();
        let e = w.spawn((Score(3),));
        *w.get_mut::<Score>(e).unwrap() = Score(4);
        assert_eq!(*w.get::<Score>(e).unwrap(), Score(4));
        assert!(w.has::<Score>(e));
        assert!(!w.has::<u8>(e));
        assert_eq!(w.count::<Score>(), 1);
        w.despawn(e);
        assert!(w.get::<Score>(e).is_none());
        assert!(!w.insert(e, (1u8,)));
        assert_eq!(w.insert_one(e, 1u8), None);
        assert_eq!(w.remove::<Score>(e), None);
    }

    #[test]
    fn clear_entities_keeps_resources() {
        let mut w = World::new();
        w.insert_resource(Score(1));
        for i in 0..10 {
            w.spawn((i,));
        }
        w.clear_entities();
        assert!(w.is_empty());
        assert_eq!(w.count::<i32>(), 0);
        assert!(w.contains_resource::<Score>());
    }
}
