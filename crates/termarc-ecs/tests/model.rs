//! Model-based testing: apply random operation sequences to both the real `World` and a
//! trivially-correct reference model, and check they agree after every step.

use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use termarc_ecs::*;

#[derive(Debug, Clone, Copy, PartialEq)]
struct A(i32);
#[derive(Debug, Clone, Copy, PartialEq)]
struct B(i32);
#[derive(Debug, Clone, Copy, PartialEq)]
struct C;

#[derive(Debug, Clone, Default)]
struct ModelEntity {
    a: Option<i32>,
    b: Option<i32>,
    c: bool,
}

#[derive(Debug, Clone)]
enum Op {
    Spawn {
        a: Option<i32>,
        b: Option<i32>,
        c: bool,
    },
    Despawn(usize),
    InsertA(usize, i32),
    InsertB(usize, i32),
    InsertC(usize),
    RemoveA(usize),
    RemoveB(usize),
    RemoveC(usize),
    AddBToA,            // query (&mut A, &B): a += b
    IncAWithoutC,       // query &mut A without C
    CommandSpawnForB,   // for each B, commands().spawn((A(b),))
    CommandDespawnNegA, // for each A < 0, commands().despawn
}

fn op() -> impl Strategy<Value = Op> {
    let idx = 0usize..64;
    let v = -50i32..50;
    prop_oneof![
        4 => (proptest::option::of(v.clone()), proptest::option::of(v.clone()), any::<bool>())
            .prop_map(|(a, b, c)| Op::Spawn { a, b, c }),
        2 => idx.clone().prop_map(Op::Despawn),
        2 => (idx.clone(), v.clone()).prop_map(|(i, x)| Op::InsertA(i, x)),
        2 => (idx.clone(), v.clone()).prop_map(|(i, x)| Op::InsertB(i, x)),
        1 => idx.clone().prop_map(Op::InsertC),
        1 => idx.clone().prop_map(Op::RemoveA),
        1 => idx.clone().prop_map(Op::RemoveB),
        1 => idx.clone().prop_map(Op::RemoveC),
        1 => Just(Op::AddBToA),
        1 => Just(Op::IncAWithoutC),
        1 => Just(Op::CommandSpawnForB),
        1 => Just(Op::CommandDespawnNegA),
    ]
}

struct Harness {
    world: World,
    /// Every entity ever created (including dead ones), in creation order.
    handles: Vec<Entity>,
    model: BTreeMap<Entity, ModelEntity>,
}

impl Harness {
    fn new() -> Self {
        Harness {
            world: World::new(),
            handles: vec![],
            model: BTreeMap::new(),
        }
    }

    fn pick(&self, i: usize) -> Option<Entity> {
        (!self.handles.is_empty()).then(|| self.handles[i % self.handles.len()])
    }

    fn apply(&mut self, op: &Op) {
        match *op {
            Op::Spawn { a, b, c } => {
                let e = self.world.spawn(());
                if let Some(a) = a {
                    self.world.insert_one(e, A(a));
                }
                if let Some(b) = b {
                    self.world.insert_one(e, B(b));
                }
                if c {
                    self.world.insert_one(e, C);
                }
                self.handles.push(e);
                self.model.insert(e, ModelEntity { a, b, c });
            }
            Op::Despawn(i) => {
                if let Some(e) = self.pick(i) {
                    let was_alive = self.model.remove(&e).is_some();
                    assert_eq!(self.world.despawn(e), was_alive);
                }
            }
            Op::InsertA(i, x) => {
                if let Some(e) = self.pick(i) {
                    let old = self.world.insert_one(e, A(x)).map(|a| a.0);
                    let m = self.model.get_mut(&e);
                    let expected = m.and_then(|m| m.a.replace(x));
                    assert_eq!(old, expected);
                }
            }
            Op::InsertB(i, x) => {
                if let Some(e) = self.pick(i) {
                    let ok = self.world.insert(e, (B(x),));
                    assert_eq!(ok, self.model.contains_key(&e));
                    if let Some(m) = self.model.get_mut(&e) {
                        m.b = Some(x);
                    }
                }
            }
            Op::InsertC(i) => {
                if let Some(e) = self.pick(i) {
                    self.world.insert_one(e, C);
                    if let Some(m) = self.model.get_mut(&e) {
                        m.c = true;
                    }
                }
            }
            Op::RemoveA(i) => {
                if let Some(e) = self.pick(i) {
                    let got = self.world.remove::<A>(e).map(|a| a.0);
                    let exp = self.model.get_mut(&e).and_then(|m| m.a.take());
                    assert_eq!(got, exp);
                }
            }
            Op::RemoveB(i) => {
                if let Some(e) = self.pick(i) {
                    let got = self.world.remove::<B>(e).map(|b| b.0);
                    let exp = self.model.get_mut(&e).and_then(|m| m.b.take());
                    assert_eq!(got, exp);
                }
            }
            Op::RemoveC(i) => {
                if let Some(e) = self.pick(i) {
                    let got = self.world.remove::<C>(e).is_some();
                    let exp = self
                        .model
                        .get_mut(&e)
                        .is_some_and(|m| std::mem::take(&mut m.c));
                    assert_eq!(got, exp);
                }
            }
            Op::AddBToA => {
                for (a, b) in self.world.query::<(&mut A, &B)>().iter() {
                    a.0 = a.0.wrapping_add(b.0);
                }
                for m in self.model.values_mut() {
                    if let (Some(a), Some(b)) = (m.a.as_mut(), m.b) {
                        *a = a.wrapping_add(b);
                    }
                }
            }
            Op::IncAWithoutC => {
                for a in self.world.query::<&mut A>().without::<C>().iter() {
                    a.0 = a.0.wrapping_add(1);
                }
                for m in self.model.values_mut() {
                    if let (Some(a), false) = (m.a.as_mut(), m.c) {
                        *a = a.wrapping_add(1);
                    }
                }
            }
            Op::CommandSpawnForB => {
                let mut new = vec![];
                for b in self.world.query::<&B>().iter() {
                    let e = self.world.commands().spawn((A(b.0),));
                    new.push((e, b.0));
                }
                self.world.flush_commands();
                for (e, b) in new {
                    self.handles.push(e);
                    self.model.insert(
                        e,
                        ModelEntity {
                            a: Some(b),
                            ..Default::default()
                        },
                    );
                }
            }
            Op::CommandDespawnNegA => {
                for (e, a) in self.world.query::<(Entity, &A)>().iter() {
                    if a.0 < 0 {
                        self.world.commands().despawn(e);
                    }
                }
                self.world.flush_commands();
                self.model.retain(|_, m| m.a.is_none_or(|a| a >= 0));
            }
        }
    }

    fn check(&self) {
        let w = &self.world;
        assert_eq!(w.len(), self.model.len(), "alive count");
        for &e in &self.handles {
            let m = self.model.get(&e);
            assert_eq!(w.is_alive(e), m.is_some(), "liveness of {e:?}");
            assert_eq!(
                w.get::<A>(e).map(|a| a.0),
                m.and_then(|m| m.a),
                "A of {e:?}"
            );
            assert_eq!(
                w.get::<B>(e).map(|b| b.0),
                m.and_then(|m| m.b),
                "B of {e:?}"
            );
            assert_eq!(w.has::<C>(e), m.is_some_and(|m| m.c), "C of {e:?}");
        }
        let set = |it: &mut dyn Iterator<Item = Entity>| it.collect::<BTreeSet<_>>();
        let expect = |f: &dyn Fn(&ModelEntity) -> bool| {
            self.model
                .iter()
                .filter(|(_, m)| f(m))
                .map(|(e, _)| *e)
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            set(&mut w.query::<(Entity, &A)>().iter().map(|t| t.0)),
            expect(&|m| m.a.is_some())
        );
        assert_eq!(
            set(&mut w.query::<(Entity, &A, &B)>().iter().map(|t| t.0)),
            expect(&|m| m.a.is_some() && m.b.is_some())
        );
        assert_eq!(
            set(&mut w.query::<Entity>().with::<B>().without::<C>().iter()),
            expect(&|m| m.b.is_some() && !m.c)
        );
        assert_eq!(set(&mut w.query::<Entity>().iter()), expect(&|_| true));
        let opt: BTreeMap<Entity, Option<i32>> = w
            .query::<(Entity, Option<&B>)>()
            .iter()
            .map(|(e, b)| (e, b.map(|b| b.0)))
            .collect();
        let exp: BTreeMap<Entity, Option<i32>> =
            self.model.iter().map(|(e, m)| (*e, m.b)).collect();
        assert_eq!(opt, exp);
        // queries never yield duplicates
        let all: Vec<Entity> = w.query::<(Entity, &A)>().iter().map(|t| t.0).collect();
        assert_eq!(all.len(), all.iter().collect::<BTreeSet<_>>().len());
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: if cfg!(miri) { 4 } else { 256 }, ..ProptestConfig::default() })]

    #[test]
    fn world_matches_model(ops in proptest::collection::vec(op(), 1..if cfg!(miri) { 30 } else { 120 })) {
        let mut h = Harness::new();
        for op in &ops {
            h.apply(op);
            h.check();
        }
    }
}

#[test]
fn generations_never_alias_after_heavy_churn() {
    let mut w = World::new();
    let mut dead = vec![];
    for round in 0..50 {
        let es: Vec<Entity> = (0..20).map(|i| w.spawn((A(round * 100 + i),))).collect();
        for e in &es {
            w.despawn(*e);
        }
        dead.extend(es);
    }
    let live = w.spawn((A(-1),));
    for e in dead {
        assert!(!w.is_alive(e));
        assert!(w.get::<A>(e).is_none());
        assert_ne!(e, live);
    }
}
