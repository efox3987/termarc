use crate::{Bundle, Component, Entity, World};
use std::cell::RefCell;

type Command = Box<dyn FnOnce(&mut World)>;

#[derive(Default)]
pub(crate) struct CommandQueue(RefCell<Vec<Command>>);

impl CommandQueue {
    fn push(&self, c: Command) {
        self.0.borrow_mut().push(c);
    }
    pub fn take(&mut self) -> Vec<Command> {
        std::mem::take(self.0.get_mut())
    }
}

/// Deferred structural changes, usable while queries borrow the world.
///
/// Commands run in the order they were queued when [`World::flush_commands`] is called
/// (the engine does this after every system). Commands targeting an entity that has been
/// despawned in the meantime are silently ignored.
///
/// ```
/// # use termarc_ecs::*;
/// struct Hp(i32);
/// let mut w = World::new();
/// w.spawn((Hp(0),));
/// w.spawn((Hp(5),));
/// for (e, hp) in w.query::<(Entity, &Hp)>().iter() {
///     if hp.0 <= 0 { w.commands().despawn(e); }
/// }
/// w.flush_commands();
/// assert_eq!(w.len(), 1);
/// ```
#[derive(Clone, Copy)]
pub struct Commands<'w> {
    world: &'w World,
}

impl<'w> Commands<'w> {
    pub(crate) fn new(world: &'w World) -> Self {
        Commands { world }
    }

    /// Queue an arbitrary closure.
    pub fn add(&self, f: impl FnOnce(&mut World) + 'static) {
        self.world.commands.push(Box::new(f));
    }

    /// Spawn an entity. Its id is valid (alive, componentless) immediately; the components
    /// are added on flush.
    pub fn spawn<B: Bundle>(&self, bundle: B) -> Entity {
        let e = self.world.reserve_entity();
        self.add(move |w| {
            w.insert(e, bundle);
        });
        e
    }

    /// Despawn an entity.
    pub fn despawn(&self, e: Entity) {
        self.add(move |w| {
            w.despawn(e);
        });
    }

    /// Insert components.
    pub fn insert<B: Bundle>(&self, e: Entity, bundle: B) {
        self.add(move |w| {
            w.insert(e, bundle);
        });
    }

    /// Remove a component.
    pub fn remove<T: Component>(&self, e: Entity) {
        self.add(move |w| {
            w.remove::<T>(e);
        });
    }

    /// Insert or replace a resource.
    pub fn insert_resource<R: Component>(&self, r: R) {
        self.add(move |w| w.insert_resource(r));
    }

    /// Remove a resource.
    pub fn remove_resource<R: Component>(&self) {
        self.add(|w| {
            w.remove_resource::<R>();
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[derive(Debug, PartialEq)]
    struct Hp(i32);
    struct Log(Vec<&'static str>);

    #[test]
    fn spawned_id_is_reserved_and_valid() {
        let mut w = World::new();
        let e = w.commands().spawn((Hp(3),));
        assert!(w.is_alive(e));
        assert!(!w.has::<Hp>(e));
        w.flush_commands();
        assert_eq!(*w.get::<Hp>(e).unwrap(), Hp(3));
    }

    #[test]
    fn commands_apply_in_order_and_nested() {
        let mut w = World::new();
        w.insert_resource(Log(vec![]));
        let c = w.commands();
        c.add(|w| w.resource_mut::<Log>().0.push("a"));
        c.add(|w| {
            w.resource_mut::<Log>().0.push("b");
            w.commands().add(|w| w.resource_mut::<Log>().0.push("d"));
        });
        c.add(|w| w.resource_mut::<Log>().0.push("c"));
        w.flush_commands();
        assert_eq!(w.resource::<Log>().0, ["a", "b", "c", "d"]);
    }

    #[test]
    fn commands_on_despawned_entity_are_ignored() {
        let mut w = World::new();
        let e = w.spawn((Hp(1),));
        let c = w.commands();
        c.despawn(e);
        c.insert(e, (5u8,));
        c.remove::<Hp>(e);
        w.flush_commands();
        assert!(!w.is_alive(e));
        assert_eq!(w.count::<u8>(), 0);
    }

    #[test]
    fn spawn_inside_query_loop() {
        let mut w = World::new();
        for i in 0..3 {
            w.spawn((Hp(i),));
        }
        for hp in w.query::<&Hp>().iter() {
            w.commands().spawn((Hp(hp.0 + 10),));
        }
        w.flush_commands();
        assert_eq!(w.count::<Hp>(), 6);
        // Unconstrained query also fine while reservations happen
        for e in w.query::<Entity>().iter() {
            if e.index() == 0 {
                w.commands().spawn(());
            }
        }
        w.flush_commands();
        assert_eq!(w.len(), 7);
    }

    #[test]
    fn resource_commands() {
        let mut w = World::new();
        w.commands().insert_resource(Hp(1));
        w.flush_commands();
        assert!(w.contains_resource::<Hp>());
        w.commands().remove_resource::<Hp>();
        w.flush_commands();
        assert!(!w.contains_resource::<Hp>());
    }
}
