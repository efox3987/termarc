//! Systems, labels, ordering constraints and schedules.

use std::any::{TypeId, type_name};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use termarc_core::{Error, Result};
use termarc_ecs::World;

/// The fixed stages of a frame, in execution order. `Startup` runs once before the first frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    /// Once, before the first frame (after plugins are built).
    Startup,
    /// Start of frame (after events swap and input collection).
    First,
    /// Zero or more times per frame at the fixed timestep.
    FixedUpdate,
    /// Before the main update.
    PreUpdate,
    /// Main game logic.
    Update,
    /// After state transitions have been applied.
    PostUpdate,
    /// Fill the [`Frame`](termarc_render::Frame) resource.
    Render,
    /// End of frame (after the frame was presented).
    Last,
}

impl Stage {
    /// Every stage, in order.
    pub const ALL: [Stage; 8] = [
        Stage::Startup,
        Stage::First,
        Stage::FixedUpdate,
        Stage::PreUpdate,
        Stage::Update,
        Stage::PostUpdate,
        Stage::Render,
        Stage::Last,
    ];
    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

/// Identifies a system for ordering constraints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemLabel {
    /// The type of a function or closure (automatic).
    Type(TypeId, &'static str),
    /// A user-chosen name (see [`Label`]).
    Named(&'static str),
}

/// A user-chosen system label: `my_system.label(Label("ai"))`, `.after(Label("ai"))`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Label(pub &'static str);

/// Things that can name a system: a function/closure value, or a [`Label`].
pub trait IntoLabel {
    /// Convert.
    fn into_label(self) -> SystemLabel;
}

impl IntoLabel for Label {
    fn into_label(self) -> SystemLabel {
        SystemLabel::Named(self.0)
    }
}

impl<F: FnMut(&mut World) + 'static> IntoLabel for F {
    fn into_label(self) -> SystemLabel {
        SystemLabel::Type(TypeId::of::<F>(), type_name::<F>())
    }
}

/// A run condition evaluated before a system each time it would run.
pub type Condition = Box<dyn FnMut(&World) -> bool>;

/// A system plus its scheduling metadata.
pub struct SystemConfig {
    name: &'static str,
    labels: Vec<SystemLabel>,
    func: Box<dyn FnMut(&mut World)>,
    conditions: Vec<Condition>,
    after: Vec<SystemLabel>,
    before: Vec<SystemLabel>,
}

impl SystemConfig {
    /// The system's name (its type name, for diagnostics).
    pub fn name(&self) -> &'static str {
        self.name
    }
}

/// Anything that can be turned into a [`SystemConfig`]: any `FnMut(&mut World)`, or a config.
pub trait IntoSystemConfig: Sized {
    /// Convert.
    fn into_config(self) -> SystemConfig;

    /// Only run when `cond` returns true. Several conditions are AND-ed.
    fn run_if(self, cond: impl FnMut(&World) -> bool + 'static) -> SystemConfig {
        let mut c = self.into_config();
        c.conditions.push(Box::new(cond));
        c
    }
    /// Run after the system(s) carrying `label` in the same stage.
    fn after(self, label: impl IntoLabel) -> SystemConfig {
        let mut c = self.into_config();
        c.after.push(label.into_label());
        c
    }
    /// Run before the system(s) carrying `label` in the same stage.
    fn before(self, label: impl IntoLabel) -> SystemConfig {
        let mut c = self.into_config();
        c.before.push(label.into_label());
        c
    }
    /// Give the system an additional label.
    fn label(self, label: Label) -> SystemConfig {
        let mut c = self.into_config();
        c.labels.push(label.into_label());
        c
    }
}

impl IntoSystemConfig for SystemConfig {
    fn into_config(self) -> SystemConfig {
        self
    }
}

impl<F: FnMut(&mut World) + 'static> IntoSystemConfig for F {
    fn into_config(self) -> SystemConfig {
        SystemConfig {
            name: type_name::<F>(),
            labels: vec![SystemLabel::Type(TypeId::of::<F>(), type_name::<F>())],
            func: Box::new(self),
            conditions: Vec::new(),
            after: Vec::new(),
            before: Vec::new(),
        }
    }
}

/// An ordered list of systems.
#[derive(Default)]
pub struct Schedule {
    name: String,
    systems: Vec<SystemConfig>,
    order: Vec<usize>,
    dirty: bool,
}

impl Schedule {
    /// An empty schedule with a name used in error messages.
    pub fn named(name: impl Into<String>) -> Self {
        Schedule {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Add a system.
    pub fn add(&mut self, sys: impl IntoSystemConfig) {
        self.systems.push(sys.into_config());
        self.dirty = true;
    }

    /// Number of systems.
    pub fn len(&self) -> usize {
        self.systems.len()
    }

    /// Whether there are no systems.
    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    /// System names in execution order (after [`Schedule::prepare`]).
    pub fn ordered_names(&mut self) -> Result<Vec<&'static str>> {
        self.prepare()?;
        Ok(self.order.iter().map(|&i| self.systems[i].name).collect())
    }

    /// Resolve ordering constraints: a stable topological sort (insertion order is kept where
    /// unconstrained). Errors on unknown labels or cycles.
    pub fn prepare(&mut self) -> Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let n = self.systems.len();
        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut indeg = vec![0usize; n];
        let find = |label: &SystemLabel| -> Vec<usize> {
            self.systems
                .iter()
                .enumerate()
                .filter(|(_, s)| s.labels.contains(label))
                .map(|(i, _)| i)
                .collect()
        };
        let label_name = |l: &SystemLabel| match l {
            SystemLabel::Type(_, n) | SystemLabel::Named(n) => *n,
        };
        for (i, s) in self.systems.iter().enumerate() {
            for (deps, is_after) in [(&s.after, true), (&s.before, false)] {
                for l in deps {
                    let targets = find(l);
                    if targets.is_empty() {
                        return Err(Error::config(format!(
                            "system `{}` in schedule `{}` is ordered {} `{}`, which is not in that schedule",
                            s.name,
                            self.name,
                            if is_after { "after" } else { "before" },
                            label_name(l)
                        )));
                    }
                    for j in targets {
                        if j == i {
                            continue;
                        }
                        let (from, to) = if is_after { (j, i) } else { (i, j) };
                        edges[from].push(to);
                        indeg[to] += 1;
                    }
                }
            }
        }
        let mut ready: BinaryHeap<Reverse<usize>> =
            (0..n).filter(|&i| indeg[i] == 0).map(Reverse).collect();
        let mut order = Vec::with_capacity(n);
        while let Some(Reverse(i)) = ready.pop() {
            order.push(i);
            for &j in &edges[i] {
                indeg[j] -= 1;
                if indeg[j] == 0 {
                    ready.push(Reverse(j));
                }
            }
        }
        if order.len() != n {
            let stuck: Vec<&str> = (0..n)
                .filter(|i| !order.contains(i))
                .map(|i| self.systems[i].name)
                .collect();
            return Err(Error::config(format!(
                "ordering cycle in schedule `{}` between: {}",
                self.name,
                stuck.join(", ")
            )));
        }
        self.order = order;
        self.dirty = false;
        Ok(())
    }

    /// Run every system whose conditions pass, flushing commands after each.
    ///
    /// Panics if ordering constraints are invalid (call [`Schedule::prepare`] first to get an
    /// error instead; [`App`](crate::App) does this when it starts).
    pub fn run(&mut self, world: &mut World) {
        if let Err(e) = self.prepare() {
            panic!("{e}");
        }
        for k in 0..self.order.len() {
            let sys = &mut self.systems[self.order[k]];
            let mut ok = true;
            for c in &mut sys.conditions {
                if !c(world) {
                    ok = false;
                    break;
                }
            }
            if ok {
                (sys.func)(world);
                world.flush_commands();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Log(Vec<&'static str>);

    fn a(w: &mut World) {
        w.resource_mut::<Log>().0.push("a");
    }
    fn b(w: &mut World) {
        w.resource_mut::<Log>().0.push("b");
    }
    fn c(w: &mut World) {
        w.resource_mut::<Log>().0.push("c");
    }

    fn run(s: &mut Schedule) -> Vec<&'static str> {
        let mut w = World::new();
        w.insert_resource(Log::default());
        s.run(&mut w);
        w.remove_resource::<Log>().unwrap().0
    }

    #[test]
    fn insertion_order_by_default() {
        let mut s = Schedule::named("t");
        s.add(c);
        s.add(a);
        s.add(b);
        assert_eq!(run(&mut s), ["c", "a", "b"]);
    }

    #[test]
    fn after_and_before() {
        let mut s = Schedule::named("t");
        s.add(a.after(b));
        s.add(b);
        s.add(c.before(b));
        assert_eq!(run(&mut s), ["c", "b", "a"]);
    }

    #[test]
    fn named_labels() {
        let mut s = Schedule::named("t");
        s.add(a.after(Label("physics")));
        s.add(b.label(Label("physics")));
        s.add(c.label(Label("physics")));
        assert_eq!(run(&mut s), ["b", "c", "a"]);
    }

    #[test]
    fn cycle_is_an_error() {
        let mut s = Schedule::named("update");
        s.add(a.after(b));
        s.add(b.after(a));
        let e = s.prepare().unwrap_err().to_string();
        assert!(e.contains("cycle") && e.contains("update"), "{e}");
    }

    #[test]
    fn unknown_label_is_an_error() {
        let mut s = Schedule::named("update");
        s.add(a.after(Label("nope")));
        let e = s.prepare().unwrap_err().to_string();
        assert!(e.contains("nope"), "{e}");
    }

    #[test]
    fn run_if_gates() {
        let mut s = Schedule::named("t");
        s.add(a.run_if(|_| false));
        s.add(b.run_if(|w| w.contains_resource::<Log>()).run_if(|_| true));
        assert_eq!(run(&mut s), ["b"]);
    }

    #[test]
    fn commands_flushed_between_systems() {
        struct Marker;
        let mut s = Schedule::named("t");
        s.add(|w: &mut World| {
            w.commands().spawn((Marker,));
        });
        s.add(|w: &mut World| {
            let n = w.count::<Marker>();
            w.resource_mut::<Log>()
                .0
                .push(if n == 1 { "seen" } else { "missing" });
        });
        assert_eq!(run(&mut s), ["seen"]);
    }
}
