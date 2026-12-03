//! Queries: typed iteration over entities that have a set of components.
//!
//! A query is built from a [`QueryData`] (what to fetch: `&T`, `&mut T`, `Entity`,
//! `Option<&T>`, `Option<&mut T>`, or tuples of these) and a [`QueryFilter`]
//! ([`With<T>`], [`Without<T>`], or tuples).
//!
//! Iteration is driven by the *smallest* storage that constrains the query, and every other
//! component is looked up through its sparse index.

use crate::sparse_set::SparseIndex;
use crate::world::World;
use crate::{Component, Entity, SparseSet};
use std::cell::{Ref, RefMut};
use std::marker::PhantomData;

/// Which entities a query needs to visit.
#[derive(Clone, Copy, Debug)]
pub enum Driver<'q> {
    /// No constraint: visit every alive entity.
    Unconstrained,
    /// Only these entities can possibly match.
    Entities(&'q [Entity]),
}

impl<'q> Driver<'q> {
    /// Keep the tighter of two constraints.
    pub fn narrow(self, other: Driver<'q>) -> Driver<'q> {
        match (self, other) {
            (Driver::Unconstrained, o) => o,
            (s, Driver::Unconstrained) => s,
            (Driver::Entities(a), Driver::Entities(b)) => {
                Driver::Entities(if b.len() < a.len() { b } else { a })
            }
        }
    }
}

/// Something that can be fetched per entity by a query.
///
/// # Safety
/// Implementations must only hand out `&mut` access to data they exclusively borrowed in
/// `borrow`, and `fetch` must return items that do not alias for distinct entities.
/// This trait is implemented by the crate for all supported shapes; you should not need to
/// implement it yourself.
pub unsafe trait QueryData {
    /// Borrow guards held for the whole query.
    type State<'w>;
    /// Per-iteration view derived from the state.
    type Fetch<'q>;
    /// What the query yields per entity.
    type Item<'q>;

    /// Acquire runtime borrows on the world (panics on conflicts).
    fn borrow(world: &World) -> Self::State<'_>;
    /// Build a fetch view from the state.
    fn init<'q, 'w: 'q>(state: &'q mut Self::State<'w>) -> Self::Fetch<'q>;
    /// Entities that could match.
    fn driver<'q>(fetch: &Self::Fetch<'q>) -> Driver<'q>;
    /// Fetch `e`'s item, or `None` if it doesn't match.
    ///
    /// # Safety
    /// For mutable data, the caller must not call this twice for the same entity while an
    /// item returned by the first call is still alive.
    unsafe fn fetch<'q>(fetch: &Self::Fetch<'q>, e: Entity) -> Option<Self::Item<'q>>;
}

/// A query filter that restricts which entities match without fetching data.
pub trait QueryFilter {
    /// Borrow guards.
    type State<'w>;
    /// View derived from the state.
    type Fetch<'q>;
    /// Acquire borrows.
    fn borrow(world: &World) -> Self::State<'_>;
    /// Build a view.
    fn init<'q, 'w: 'q>(state: &'q Self::State<'w>) -> Self::Fetch<'q>;
    /// Entities that could match.
    fn driver<'q>(fetch: &Self::Fetch<'q>) -> Driver<'q>;
    /// Whether `e` passes.
    fn matches(fetch: &Self::Fetch<'_>, e: Entity) -> bool;
}

// ------------------------------------------------------------------------- data impls

unsafe impl QueryData for Entity {
    type State<'w> = ();
    type Fetch<'q> = ();
    type Item<'q> = Entity;
    fn borrow(_: &World) -> Self::State<'_> {}
    fn init<'q, 'w: 'q>(_: &'q mut Self::State<'w>) -> Self::Fetch<'q> {}
    fn driver<'q>(_: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Unconstrained
    }
    unsafe fn fetch<'q>(_: &Self::Fetch<'q>, e: Entity) -> Option<Self::Item<'q>> {
        Some(e)
    }
}

unsafe impl<T: Component> QueryData for &T {
    type State<'w> = Option<Ref<'w, SparseSet<T>>>;
    type Fetch<'q> = Option<&'q SparseSet<T>>;
    type Item<'q> = &'q T;
    fn borrow(world: &World) -> Self::State<'_> {
        world.borrow_storage::<T>()
    }
    fn init<'q, 'w: 'q>(state: &'q mut Self::State<'w>) -> Self::Fetch<'q> {
        state.as_deref()
    }
    fn driver<'q>(fetch: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Entities(fetch.map_or(&[], |s| s.entities()))
    }
    unsafe fn fetch<'q>(fetch: &Self::Fetch<'q>, e: Entity) -> Option<&'q T> {
        fetch.and_then(|s| s.get(e))
    }
}

/// Fetch view for `&mut T`: disjoint field borrows of the storage plus a raw data pointer.
pub struct MutFetch<'q, T> {
    sparse: &'q SparseIndex,
    entities: &'q [Entity],
    data: *mut T,
    _marker: PhantomData<&'q mut [T]>,
}

unsafe impl<T: Component> QueryData for &mut T {
    type State<'w> = Option<RefMut<'w, SparseSet<T>>>;
    type Fetch<'q> = Option<MutFetch<'q, T>>;
    type Item<'q> = &'q mut T;
    fn borrow(world: &World) -> Self::State<'_> {
        world.borrow_storage_mut::<T>()
    }
    fn init<'q, 'w: 'q>(state: &'q mut Self::State<'w>) -> Self::Fetch<'q> {
        state.as_deref_mut().map(|s| {
            let SparseSet {
                sparse,
                entities,
                data,
            } = s;
            MutFetch {
                sparse: &*sparse,
                entities: entities.as_slice(),
                data: data.as_mut_ptr(),
                _marker: PhantomData,
            }
        })
    }
    fn driver<'q>(fetch: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Entities(fetch.as_ref().map_or(&[], |f| f.entities))
    }
    unsafe fn fetch<'q>(fetch: &Self::Fetch<'q>, e: Entity) -> Option<&'q mut T> {
        let f = fetch.as_ref()?;
        let i = SparseSet::<T>::dense_index(f.sparse, f.entities, e)?;
        // SAFETY: `i < entities.len() == data.len()` (dense_index validated it), `data` was
        // derived from an exclusive borrow (`RefMut`) that lives for `'q`, and the caller
        // guarantees no other live `&mut` to the same entity (hence same index) exists.
        Some(unsafe { &mut *f.data.add(i) })
    }
}

unsafe impl<T: Component> QueryData for Option<&T> {
    type State<'w> = <&'static T as QueryData>::State<'w>;
    type Fetch<'q> = <&'static T as QueryData>::Fetch<'q>;
    type Item<'q> = Option<&'q T>;
    fn borrow(world: &World) -> Self::State<'_> {
        <&T as QueryData>::borrow(world)
    }
    fn init<'q, 'w: 'q>(state: &'q mut Self::State<'w>) -> Self::Fetch<'q> {
        <&T as QueryData>::init(state)
    }
    fn driver<'q>(_: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Unconstrained
    }
    unsafe fn fetch<'q>(fetch: &Self::Fetch<'q>, e: Entity) -> Option<Option<&'q T>> {
        // SAFETY: shared access only.
        Some(unsafe { <&T as QueryData>::fetch(fetch, e) })
    }
}

unsafe impl<T: Component> QueryData for Option<&mut T> {
    type State<'w> = <&'static mut T as QueryData>::State<'w>;
    type Fetch<'q> = <&'static mut T as QueryData>::Fetch<'q>;
    type Item<'q> = Option<&'q mut T>;
    fn borrow(world: &World) -> Self::State<'_> {
        <&mut T as QueryData>::borrow(world)
    }
    fn init<'q, 'w: 'q>(state: &'q mut Self::State<'w>) -> Self::Fetch<'q> {
        <&mut T as QueryData>::init(state)
    }
    fn driver<'q>(_: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Unconstrained
    }
    unsafe fn fetch<'q>(fetch: &Self::Fetch<'q>, e: Entity) -> Option<Option<&'q mut T>> {
        // SAFETY: forwarded caller contract.
        Some(unsafe { <&mut T as QueryData>::fetch(fetch, e) })
    }
}

macro_rules! tuple_query_data {
    ($($name:ident),+) => {
        #[allow(non_snake_case)]
        unsafe impl<$($name: QueryData),+> QueryData for ($($name,)+) {
            type State<'w> = ($($name::State<'w>,)+);
            type Fetch<'q> = ($($name::Fetch<'q>,)+);
            type Item<'q> = ($($name::Item<'q>,)+);
            fn borrow(world: &World) -> Self::State<'_> {
                ($($name::borrow(world),)+)
            }
            fn init<'q, 'w: 'q>(state: &'q mut Self::State<'w>) -> Self::Fetch<'q> {
                let ($($name,)+) = state;
                ($($name::init($name),)+)
            }
            fn driver<'q>(fetch: &Self::Fetch<'q>) -> Driver<'q> {
                let ($($name,)+) = fetch;
                let d = Driver::Unconstrained;
                $(let d = d.narrow($name::driver($name));)+
                d
            }
            unsafe fn fetch<'q>(fetch: &Self::Fetch<'q>, e: Entity) -> Option<Self::Item<'q>> {
                let ($($name,)+) = fetch;
                // SAFETY: forwarded caller contract; distinct element types use distinct
                // storages (aliasing combinations panic in `borrow`).
                Some(($(unsafe { $name::fetch($name, e)? },)+))
            }
        }
    };
}

tuple_query_data!(A);
tuple_query_data!(A, B);
tuple_query_data!(A, B, C);
tuple_query_data!(A, B, C, D);
tuple_query_data!(A, B, C, D, E);
tuple_query_data!(A, B, C, D, E, F);
tuple_query_data!(A, B, C, D, E, F, G);
tuple_query_data!(A, B, C, D, E, F, G, H);

// ----------------------------------------------------------------------- filter impls

/// Filter: only entities that have a `T`.
pub struct With<T>(PhantomData<fn() -> T>);
/// Filter: only entities that do not have a `T`.
pub struct Without<T>(PhantomData<fn() -> T>);

impl QueryFilter for () {
    type State<'w> = ();
    type Fetch<'q> = ();
    fn borrow(_: &World) -> Self::State<'_> {}
    fn init<'q, 'w: 'q>(_: &'q Self::State<'w>) -> Self::Fetch<'q> {}
    fn driver<'q>(_: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Unconstrained
    }
    fn matches(_: &Self::Fetch<'_>, _: Entity) -> bool {
        true
    }
}

impl<T: Component> QueryFilter for With<T> {
    type State<'w> = Option<Ref<'w, SparseSet<T>>>;
    type Fetch<'q> = Option<&'q SparseSet<T>>;
    fn borrow(world: &World) -> Self::State<'_> {
        world.borrow_storage::<T>()
    }
    fn init<'q, 'w: 'q>(state: &'q Self::State<'w>) -> Self::Fetch<'q> {
        state.as_deref()
    }
    fn driver<'q>(fetch: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Entities(fetch.map_or(&[], |s| s.entities()))
    }
    fn matches(fetch: &Self::Fetch<'_>, e: Entity) -> bool {
        fetch.is_some_and(|s| s.contains(e))
    }
}

impl<T: Component> QueryFilter for Without<T> {
    type State<'w> = Option<Ref<'w, SparseSet<T>>>;
    type Fetch<'q> = Option<&'q SparseSet<T>>;
    fn borrow(world: &World) -> Self::State<'_> {
        world.borrow_storage::<T>()
    }
    fn init<'q, 'w: 'q>(state: &'q Self::State<'w>) -> Self::Fetch<'q> {
        state.as_deref()
    }
    fn driver<'q>(_: &Self::Fetch<'q>) -> Driver<'q> {
        Driver::Unconstrained
    }
    fn matches(fetch: &Self::Fetch<'_>, e: Entity) -> bool {
        !fetch.is_some_and(|s| s.contains(e))
    }
}

macro_rules! tuple_filter {
    ($($name:ident),+) => {
        #[allow(non_snake_case)]
        impl<$($name: QueryFilter),+> QueryFilter for ($($name,)+) {
            type State<'w> = ($($name::State<'w>,)+);
            type Fetch<'q> = ($($name::Fetch<'q>,)+);
            fn borrow(world: &World) -> Self::State<'_> {
                ($($name::borrow(world),)+)
            }
            fn init<'q, 'w: 'q>(state: &'q Self::State<'w>) -> Self::Fetch<'q> {
                let ($($name,)+) = state;
                ($($name::init($name),)+)
            }
            fn driver<'q>(fetch: &Self::Fetch<'q>) -> Driver<'q> {
                let ($($name,)+) = fetch;
                let d = Driver::Unconstrained;
                $(let d = d.narrow($name::driver($name));)+
                d
            }
            fn matches(fetch: &Self::Fetch<'_>, e: Entity) -> bool {
                let ($($name,)+) = fetch;
                true $(&& $name::matches($name, e))+
            }
        }
    };
}

tuple_filter!(A);
tuple_filter!(A, B);
tuple_filter!(A, B, C);
tuple_filter!(A, B, C, D);

// ------------------------------------------------------------------- borrow + iterator

/// A query with its storages borrowed. Iterate with [`QueryBorrow::iter`].
pub struct QueryBorrow<'w, Q: QueryData, F: QueryFilter = ()> {
    world: &'w World,
    state: Q::State<'w>,
    filter: F::State<'w>,
}

impl<'w, Q: QueryData, F: QueryFilter> QueryBorrow<'w, Q, F> {
    pub(crate) fn new(world: &'w World) -> Self {
        QueryBorrow {
            world,
            state: Q::borrow(world),
            filter: F::borrow(world),
        }
    }

    /// Additionally require component `T`.
    pub fn with<T: Component>(self) -> QueryBorrow<'w, Q, (F, With<T>)> {
        QueryBorrow {
            world: self.world,
            filter: (self.filter, With::<T>::borrow(self.world)),
            state: self.state,
        }
    }

    /// Additionally require the absence of component `T`.
    pub fn without<T: Component>(self) -> QueryBorrow<'w, Q, (F, Without<T>)> {
        QueryBorrow {
            world: self.world,
            filter: (self.filter, Without::<T>::borrow(self.world)),
            state: self.state,
        }
    }

    /// Iterate matching entities.
    pub fn iter(&mut self) -> QueryIter<'_, Q, F> {
        let fetch = Q::init(&mut self.state);
        let filter = F::init(&self.filter);
        let entities = match Q::driver(&fetch).narrow(F::driver(&filter)) {
            Driver::Entities(s) => EntitySource::Slice(s.iter()),
            Driver::Unconstrained => EntitySource::Owned(self.world.entities().into_iter()),
        };
        QueryIter {
            fetch,
            filter,
            entities,
        }
    }

    /// Fetch a single entity's item, if it matches.
    pub fn get(&mut self, e: Entity) -> Option<Q::Item<'_>> {
        if !self.world.is_alive(e) {
            return None;
        }
        let filter = F::init(&self.filter);
        if !F::matches(&filter, e) {
            return None;
        }
        let fetch = Q::init(&mut self.state);
        // SAFETY: a single fetch; the returned item borrows `self` mutably, preventing others.
        unsafe { Q::fetch(&fetch, e) }
    }

    /// Whether `e` matches the query.
    pub fn contains(&mut self, e: Entity) -> bool {
        self.get(e).is_some()
    }

    /// Number of matching entities.
    pub fn count(&mut self) -> usize {
        self.iter().count()
    }

    /// The first match (in storage order), handy for singletons like the player.
    pub fn single(&mut self) -> Option<Q::Item<'_>> {
        self.iter().next()
    }
}

enum EntitySource<'q> {
    Slice(std::slice::Iter<'q, Entity>),
    Owned(std::vec::IntoIter<Entity>),
}

impl Iterator for EntitySource<'_> {
    type Item = Entity;
    fn next(&mut self) -> Option<Entity> {
        match self {
            EntitySource::Slice(it) => it.next().copied(),
            EntitySource::Owned(it) => it.next(),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            EntitySource::Slice(it) => it.size_hint(),
            EntitySource::Owned(it) => it.size_hint(),
        }
    }
}

/// Iterator over a query's matches.
pub struct QueryIter<'q, Q: QueryData, F: QueryFilter> {
    fetch: Q::Fetch<'q>,
    filter: F::Fetch<'q>,
    entities: EntitySource<'q>,
}

impl<'q, Q: QueryData, F: QueryFilter> Iterator for QueryIter<'q, Q, F> {
    type Item = Q::Item<'q>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let e = self.entities.next()?;
            if !F::matches(&self.filter, e) {
                continue;
            }
            // SAFETY: the entity source never yields the same entity twice (dense storage
            // entities and the alive list are both duplicate-free), so mutable items never alias.
            if let Some(item) = unsafe { Q::fetch(&self.fetch, e) } {
                return Some(item);
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, self.entities.size_hint().1)
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[derive(Debug, PartialEq, Clone, Copy)]
    struct A(i32);
    #[derive(Debug, PartialEq, Clone, Copy)]
    struct B(i32);
    #[derive(Debug, PartialEq, Clone, Copy)]
    struct C;

    fn world() -> (World, Vec<Entity>) {
        let mut w = World::new();
        let e = vec![
            w.spawn((A(1),)),
            w.spawn((A(2), B(20))),
            w.spawn((B(30),)),
            w.spawn((A(4), B(40), C)),
            w.spawn(()),
        ];
        (w, e)
    }

    #[test]
    fn single_and_tuple_queries() {
        let (w, e) = world();
        let mut a: Vec<i32> = w.query::<&A>().iter().map(|a| a.0).collect();
        a.sort();
        assert_eq!(a, [1, 2, 4]);
        let mut ab: Vec<(Entity, i32, i32)> = w
            .query::<(Entity, &A, &B)>()
            .iter()
            .map(|(e, a, b)| (e, a.0, b.0))
            .collect();
        ab.sort();
        assert_eq!(ab, [(e[1], 2, 20), (e[3], 4, 40)]);
        assert_eq!(w.query::<Entity>().count(), 5);
        assert_eq!(w.query::<(&A, &B, &C)>().count(), 1);
    }

    #[test]
    fn mutation_through_query() {
        let (w, _) = world();
        for (a, b) in w.query::<(&mut A, &B)>().iter() {
            a.0 += b.0;
        }
        let mut a: Vec<i32> = w.query::<&A>().iter().map(|a| a.0).collect();
        a.sort();
        assert_eq!(a, [1, 22, 44]);
    }

    #[test]
    fn option_fetch() {
        let (w, _) = world();
        let mut v: Vec<(i32, Option<i32>)> = w
            .query::<(&A, Option<&B>)>()
            .iter()
            .map(|(a, b)| (a.0, b.map(|b| b.0)))
            .collect();
        v.sort();
        assert_eq!(v, [(1, None), (2, Some(20)), (4, Some(40))]);
        for (_, b) in w.query::<(&A, Option<&mut B>)>().iter() {
            if let Some(b) = b {
                b.0 = 0;
            }
        }
        assert_eq!(w.query::<&B>().iter().filter(|b| b.0 == 0).count(), 2);
        // Option on a never-seen type: all None
        assert_eq!(
            w.query::<(&A, Option<&u64>)>()
                .iter()
                .filter(|(_, x)| x.is_none())
                .count(),
            3
        );
    }

    #[test]
    fn filters() {
        let (w, e) = world();
        let with: Vec<Entity> = w.query::<Entity>().with::<B>().with::<A>().iter().collect();
        assert_eq!(with.len(), 2);
        let mut without: Vec<Entity> = w.query::<Entity>().without::<A>().iter().collect();
        without.sort();
        assert_eq!(without, [e[2], e[4]]);
        assert_eq!(w.query_filtered::<&A, (With<B>, Without<C>)>().count(), 1);
        assert_eq!(w.query::<&A>().with::<u64>().count(), 0);
        assert_eq!(w.query::<&u64>().count(), 0);
    }

    #[test]
    fn get_single_and_contains() {
        let (w, e) = world();
        let mut q = w.query::<(&A, &B)>();
        assert_eq!(q.get(e[1]).map(|(a, b)| (a.0, b.0)), Some((2, 20)));
        assert!(q.get(e[0]).is_none());
        assert!(q.contains(e[3]));
        drop(q);
        assert_eq!(w.query::<&C>().single().copied(), Some(C));
        let mut q = w.query::<&mut A>().without::<B>();
        q.get(e[0]).unwrap().0 = 100;
        assert!(q.get(e[1]).is_none());
        drop(q);
        assert_eq!(w.get::<A>(e[0]).unwrap().0, 100);
    }

    #[test]
    fn get_on_dead_entity_is_none() {
        let (mut w, e) = world();
        w.despawn(e[0]);
        assert!(w.query::<Entity>().get(e[0]).is_none());
        assert!(w.query::<&A>().get(e[0]).is_none());
    }

    #[test]
    fn nested_shared_queries_ok() {
        let (w, _) = world();
        let mut n = 0;
        for a in w.query::<&A>().iter() {
            for b in w.query::<&A>().iter() {
                n += a.0 * b.0;
            }
        }
        assert_eq!(n, 49);
    }

    #[test]
    fn query_while_holding_other_component() {
        let (w, e) = world();
        let b = w.get::<B>(e[1]).unwrap();
        for a in w.query::<&mut A>().iter() {
            a.0 += b.0;
        }
    }

    #[test]
    #[should_panic(expected = "borrow conflict")]
    fn aliasing_mut_and_shared_panics() {
        let (w, _) = world();
        let _ = w.query::<(&mut A, &A)>();
    }

    #[test]
    #[should_panic(expected = "borrow conflict")]
    fn aliasing_two_mut_panics() {
        let (w, _) = world();
        let _ = w.query::<(&mut A, &mut A)>();
    }

    #[test]
    #[should_panic(expected = "borrow conflict")]
    fn nested_mut_query_panics() {
        let (w, _) = world();
        let mut q = w.query::<&mut A>();
        for _ in q.iter() {
            let _ = w.get::<A>(Entity::from_bits(1 << 32).unwrap());
        }
    }

    #[test]
    fn eight_tuple() {
        #[derive(Clone, Copy)]
        struct D;
        #[derive(Clone, Copy)]
        struct E;
        #[derive(Clone, Copy)]
        struct F;
        #[derive(Clone, Copy)]
        struct G;
        let mut w = World::new();
        let e = w.spawn((A(1), B(2), C, D, E, F, G));
        let mut q = w.query::<(Entity, &A, &mut B, &C, &D, &E, &F, &G)>();
        let (ent, a, b, ..) = q.single().unwrap();
        assert_eq!(ent, e);
        b.0 += a.0;
        drop(q);
        assert_eq!(w.get::<B>(e).unwrap().0, 3);
    }

    #[test]
    fn iterates_smallest_driver() {
        // correctness check rather than perf: many A, few B
        let mut w = World::new();
        for i in 0..1000 {
            w.spawn((A(i),));
        }
        let x = w.spawn((A(7), B(1)));
        let got: Vec<Entity> = w.query::<(Entity, &A, &B)>().iter().map(|t| t.0).collect();
        assert_eq!(got, [x]);
    }
}
