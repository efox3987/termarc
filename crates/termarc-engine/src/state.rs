//! A stack-based finite state machine with enter/exit schedules.

use crate::Schedule;
use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;
use termarc_core::Result;
use termarc_ecs::{Component, World};

/// Types usable as states (typically a small `enum`).
pub trait StateValue: Clone + Eq + Hash + Debug + 'static {}
impl<T: Clone + Eq + Hash + Debug + 'static> StateValue for T {}

/// The current state, as a stack: the top is "the" state; lower entries are paused states
/// beneath an overlay (e.g. gameplay under an inventory screen).
#[derive(Debug, Clone)]
pub struct State<S: StateValue> {
    stack: Vec<S>,
}

impl<S: StateValue> State<S> {
    /// The active (top) state.
    pub fn get(&self) -> &S {
        self.stack.last().expect("state stack is never empty")
    }
    /// The whole stack, bottom first.
    pub fn stack(&self) -> &[S] {
        &self.stack
    }
    /// Whether `s` is anywhere in the stack.
    pub fn contains(&self, s: &S) -> bool {
        self.stack.contains(s)
    }
}

#[derive(Debug, Clone)]
enum Transition<S> {
    Set(S),
    Push(S),
    Pop,
    PopToBottom,
}

/// Queue state changes; they are applied after `Update`, in order.
#[derive(Debug, Clone)]
pub struct NextState<S: StateValue>(Vec<Transition<S>>);

impl<S: StateValue> Default for NextState<S> {
    fn default() -> Self {
        NextState(Vec::new())
    }
}

impl<S: StateValue> NextState<S> {
    /// Replace the top state (runs `OnExit(old)` then `OnEnter(new)`). No-op if equal.
    pub fn set(&mut self, s: S) {
        self.0.push(Transition::Set(s));
    }
    /// Push an overlay state (runs `OnEnter(new)`; the state below stays, paused).
    pub fn push(&mut self, s: S) {
        self.0.push(Transition::Push(s));
    }
    /// Pop the top state (runs `OnExit(top)`). Ignored if only one state remains.
    pub fn pop(&mut self) {
        self.0.push(Transition::Pop);
    }
    /// Pop every overlay, leaving only the bottom state (runs `OnExit` for each, top first).
    pub fn pop_to_bottom(&mut self) {
        self.0.push(Transition::PopToBottom);
    }
    /// Clear all overlays, then [`set`](Self::set) the bottom state to `s`.
    pub fn reset(&mut self, s: S) {
        self.pop_to_bottom();
        self.set(s);
    }
    /// Whether transitions are queued.
    pub fn is_pending(&self) -> bool {
        !self.0.is_empty()
    }
}

/// Schedule target: systems run when `S` becomes the top state.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OnEnter<S>(pub S);
/// Schedule target: systems run when `S` stops being in the stack (replaced or popped).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OnExit<S>(pub S);

pub(crate) struct StateSchedules<S: StateValue> {
    pub enter: HashMap<S, Schedule>,
    pub exit: HashMap<S, Schedule>,
    initialized: bool,
}

impl<S: StateValue> Default for StateSchedules<S> {
    fn default() -> Self {
        StateSchedules {
            enter: HashMap::new(),
            exit: HashMap::new(),
            initialized: false,
        }
    }
}

pub(crate) fn init_state<S: StateValue>(world: &mut World, initial: S) {
    world.insert_resource(State {
        stack: vec![initial],
    });
    world.insert_resource(NextState::<S>::default());
    world.insert_resource(StateSchedules::<S>::default());
}

pub(crate) fn validate_state<S: StateValue>(world: &mut World) -> Result<()> {
    let mut guard = world.resource_mut::<StateSchedules<S>>();
    let sched = &mut *guard;
    for s in sched.enter.values_mut().chain(sched.exit.values_mut()) {
        s.prepare()?;
    }
    Ok(())
}

const MAX_CHAINED_TRANSITIONS: usize = 64;

/// Apply queued transitions for `S` (and run the initial `OnEnter` the first time).
pub(crate) fn apply_transitions<S: StateValue>(world: &mut World) {
    let Some(mut sched) = world.remove_resource::<StateSchedules<S>>() else {
        return;
    };
    let run = |map: &mut HashMap<S, Schedule>, s: &S, world: &mut World| {
        if let Some(schedule) = map.get_mut(s) {
            schedule.run(world);
        }
    };
    if !sched.initialized {
        sched.initialized = true;
        let cur = world.resource::<State<S>>().get().clone();
        run(&mut sched.enter, &cur, world);
    }
    let mut applied = 0;
    loop {
        let queued = std::mem::take(&mut world.resource_mut::<NextState<S>>().0);
        if queued.is_empty() {
            break;
        }
        for t in queued {
            applied += 1;
            assert!(
                applied <= MAX_CHAINED_TRANSITIONS,
                "more than {MAX_CHAINED_TRANSITIONS} chained transitions of {} in one frame: \
                 OnEnter/OnExit systems are probably re-triggering each other",
                std::any::type_name::<S>()
            );
            match t {
                Transition::Set(new) => {
                    let old = world.resource::<State<S>>().get().clone();
                    if old == new {
                        continue;
                    }
                    run(&mut sched.exit, &old, world);
                    *world
                        .resource_mut::<State<S>>()
                        .stack
                        .last_mut()
                        .expect("non-empty") = new.clone();
                    run(&mut sched.enter, &new, world);
                }
                Transition::Push(new) => {
                    world.resource_mut::<State<S>>().stack.push(new.clone());
                    run(&mut sched.enter, &new, world);
                }
                Transition::Pop => {
                    let popped = {
                        let mut st = world.resource_mut::<State<S>>();
                        if st.stack.len() > 1 {
                            st.stack.pop()
                        } else {
                            None
                        }
                    };
                    match popped {
                        Some(old) => run(&mut sched.exit, &old, world),
                        None => log::warn!(
                            "ignored pop of the last {} state",
                            std::any::type_name::<S>()
                        ),
                    }
                }
                Transition::PopToBottom => loop {
                    let popped = {
                        let mut st = world.resource_mut::<State<S>>();
                        if st.stack.len() > 1 {
                            st.stack.pop()
                        } else {
                            None
                        }
                    };
                    match popped {
                        Some(old) => run(&mut sched.exit, &old, world),
                        None => break,
                    }
                },
            }
        }
    }
    world.insert_resource(sched);
}

/// Run condition: the top state equals `s`.
pub fn in_state<S: StateValue>(s: S) -> impl FnMut(&World) -> bool {
    move |w| {
        w.get_resource::<State<S>>()
            .is_some_and(|st| *st.get() == s)
    }
}

/// Run condition: `s` is anywhere in the state stack (e.g. render gameplay under overlays).
pub fn state_in_stack<S: StateValue>(s: S) -> impl FnMut(&World) -> bool {
    move |w| {
        w.get_resource::<State<S>>()
            .is_some_and(|st| st.contains(&s))
    }
}

/// Run condition: a resource of type `R` exists.
pub fn resource_exists<R: Component>() -> impl FnMut(&World) -> bool {
    |w| w.contains_resource::<R>()
}
