//! The physics step: sub-stepped integration, speculative contacts, sequential impulses,
//! restitution, position projection, sleeping and collision events.
//!
//! Each fixed step is split into `n` sub-steps (more when bodies move fast relative to their
//! size). Every sub-step:
//! 1. integrates velocities (forces, gravity, damping);
//! 2. gathers contacts: circle–circle via a sort-and-sweep broadphase, circle–tile against
//!    [`Terrain`]. Contacts are *speculative*: pairs that are still apart but could touch
//!    within the sub-step are included, and may only close their gap, which is what stops
//!    fast bodies tunnelling through 1-unit walls;
//! 3. solves velocity constraints (normal + Coulomb friction) with sequential impulses,
//!    then applies restitution from the pre-solve approach speed (energy-exact bounces);
//! 4. integrates positions and projects out any remaining overlap (positions only, so
//!    correction never adds energy).
//!
//! Bodies that stay slow for a while fall asleep and cost nothing until touched, pushed or the
//! terrain changes. Everything iterates in entity order, so runs are deterministic.

use std::collections::BTreeMap;

use termarc_core::{Point, Rect, Vec2};
use termarc_ecs::{Entity, World};

use crate::collider::{Circle, Collider, circle_tile, layers};
use crate::terrain::Terrain;
use crate::{PhysicsSettings, PhysicsStats, RigidBody};

/// Allowed overlap before position correction kicks in.
const SLOP: f32 = 0.01;
/// Fraction of the overlap removed per projection pass.
const BETA: f32 = 0.8;
const PROJECTION_PASSES: usize = 3;

/// Reported when bodies hit something hard enough (see [`PhysicsSettings::event_speed`]).
/// One event per colliding pair per fixed step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollisionEvent {
    /// The body (for body pairs, the one with the lower entity index).
    pub a: Entity,
    /// The other body, or `None` for terrain.
    pub b: Option<Entity>,
    /// Unit direction `a` was pushed (for terrain: the rock's surface normal).
    pub normal: Vec2,
    /// Average contact point.
    pub point: Vec2,
    /// Total normal impulse over the step (≈ mass × change in velocity).
    pub impulse: f32,
    /// Approach speed along the normal just before impact.
    pub speed: f32,
}

/// Everything touching at the end of the last fixed step (a resource), e.g. "is the ship
/// standing on the pad?". Same fields as [`CollisionEvent`], with no speed threshold.
#[derive(Clone, Debug, Default)]
pub struct Contacts {
    list: Vec<CollisionEvent>,
}

impl Contacts {
    /// All touching pairs.
    pub fn iter(&self) -> impl Iterator<Item = &CollisionEvent> {
        self.list.iter()
    }

    /// Contacts involving `e`, with `normal` flipped so it is always the direction `e` was
    /// pushed, and `b` the other party.
    pub fn of(&self, e: Entity) -> impl Iterator<Item = CollisionEvent> + '_ {
        self.list.iter().filter_map(move |c| {
            if c.a == e {
                Some(*c)
            } else if c.b == Some(e) {
                Some(CollisionEvent {
                    a: e,
                    b: Some(c.a),
                    normal: -c.normal,
                    ..*c
                })
            } else {
                None
            }
        })
    }

    /// Surface normal of the terrain `e` is resting on or touching, if any.
    pub fn terrain_normal(&self, e: Entity) -> Option<Vec2> {
        self.list
            .iter()
            .find(|c| c.a == e && c.b.is_none())
            .map(|c| c.normal)
    }

    /// Number of touching pairs.
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether nothing touches.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

struct Slot {
    entity: Entity,
    body: RigidBody,
    circles: (usize, usize),
    has_collider: bool,
    restitution: f32,
    friction: f32,
    rolling: f32,
    layers: u32,
    mask: u32,
    bounding: f32,
    min_radius: f32,
}

impl Slot {
    fn inv(&self) -> (f32, f32) {
        if self.body.is_movable() {
            (self.body.inv_mass, self.body.inv_inertia)
        } else {
            (0.0, 0.0)
        }
    }
    /// Kinematic bodies moving, or awake dynamic ones: can disturb sleepers.
    fn active(&self) -> bool {
        self.body.is_movable()
            || (self.body.kind == crate::BodyKind::Kinematic
                && (self.body.vel != Vec2::ZERO || self.body.ang_vel != 0.0))
    }
    fn speed(&self) -> f32 {
        self.body.vel.length() + self.body.ang_vel.abs() * self.bounding
    }
}

#[derive(Clone, Copy)]
enum Other {
    Body { slot: usize, circle: usize },
    Tile(Point),
}

struct Candidate {
    a: usize,
    circle_a: usize,
    other: Other,
    /// From `a` toward the other party.
    normal: Vec2,
    gap: f32,
    point: Vec2,
}

struct Constraint {
    a: usize,
    b: Option<usize>,
    circle_a: usize,
    other: Other,
    n: Vec2,
    ra: Vec2,
    rb: Vec2,
    kn: f32,
    kt: f32,
    gap: f32,
    vn_pre: f32,
    mu: f32,
    e: f32,
    /// Rolling resistance × radius.
    roll: f32,
    jn: f32,
    jt: f32,
    jr: f32,
    point: Vec2,
}

#[derive(Default)]
struct Aggregate {
    impulse: f32,
    speed: f32,
    normal: Vec2,
    point: Vec2,
}

/// Run one fixed step of `dt` seconds on `world`.
pub(crate) fn simulate(world: &mut World, dt: f32) {
    let settings = *world.resource::<PhysicsSettings>();
    let mut circles: Vec<Circle> = Vec::new();
    let mut slots: Vec<Slot> = Vec::new();
    for (entity, body, collider) in world
        .query::<(Entity, &RigidBody, Option<&Collider>)>()
        .iter()
    {
        let start = circles.len();
        let (has, e, mu, roll, lay, mask, bound, minr) = match collider {
            Some(c) => {
                circles.extend_from_slice(&c.circles);
                (
                    true,
                    c.restitution,
                    c.friction,
                    c.rolling,
                    c.layers,
                    c.mask,
                    c.bounding_radius(),
                    c.min_radius(),
                )
            }
            None => (false, 0.0, 0.0, 0.0, 0, 0, 0.0, f32::INFINITY),
        };
        slots.push(Slot {
            entity,
            body: *body,
            circles: (start, circles.len()),
            has_collider: has,
            restitution: e,
            friction: mu,
            rolling: roll,
            layers: lay,
            mask,
            bounding: bound,
            min_radius: minr,
        });
    }
    let key = |s: &Slot| (s.entity.index(), s.entity.generation());
    if !slots.is_sorted_by_key(key) {
        slots.sort_by_key(key);
    }

    // terrain edits can remove a sleeper's support: wake bodies near the changed area
    let dirty = world
        .get_resource_mut::<Terrain>()
        .and_then(|mut t| t.take_dirty());
    if let Some(d) = dirty {
        for s in &mut slots {
            let reach = s.bounding + 2.0;
            let around = Rect::new(
                (s.body.pos.x - reach).floor() as i32,
                (s.body.pos.y - reach).floor() as i32,
                (2.0 * reach).ceil() as i32 + 1,
                (2.0 * reach).ceil() as i32 + 1,
            );
            if s.body.is_sleeping() && around.intersects(&d) {
                s.body.wake();
            }
        }
    }
    let terrain_guard = world.get_resource::<Terrain>();
    let terrain = terrain_guard.as_deref();

    // sub-steps: keep per-sub-step motion under half the body's smallest radius
    let mut n = 1u32;
    for s in slots.iter().filter(|s| s.has_collider && s.active()) {
        let motion = s.speed() * dt;
        let need = (motion / (0.5 * s.min_radius)).ceil();
        if need.is_finite() {
            n = n.max(need as u32);
        }
    }
    let n = n.clamp(1, settings.max_substeps.max(1));
    let h = dt / n as f32;

    for s in &mut slots {
        s.body.begin_step();
    }
    let mut aggregates: BTreeMap<(usize, usize), Aggregate> = BTreeMap::new();
    let mut contact_count = 0;
    for _ in 0..n {
        for s in &mut slots {
            s.body
                .integrate_velocity(h, settings.gravity, settings.max_speed);
        }
        let candidates = gather(&mut slots, &circles, terrain, h, &settings);
        let mut cons = build(&slots, &circles, terrain, candidates);
        contact_count = cons.len();
        for _ in 0..settings.iterations.max(1) {
            for c in &mut cons {
                solve_normal(&mut slots, c, h);
                solve_friction(&mut slots, c);
                solve_rolling(&mut slots, c);
            }
        }
        for c in &mut cons {
            solve_restitution(&mut slots, c, settings.restitution_threshold);
        }
        for s in &mut slots {
            s.body.integrate_position(h);
        }
        for _ in 0..PROJECTION_PASSES {
            for c in &cons {
                project(&mut slots, &circles, terrain, c);
            }
        }
        for c in &cons {
            if c.jn <= 0.0 {
                continue;
            }
            let key = (c.a, c.b.unwrap_or(usize::MAX));
            let agg = aggregates.entry(key).or_default();
            agg.impulse += c.jn;
            agg.speed = agg.speed.max(-c.vn_pre);
            agg.normal -= c.n * c.jn;
            agg.point += c.point * c.jn;
        }
    }

    // sleep
    for s in &mut slots {
        s.body.clear_forces();
        if !s.body.is_movable() {
            continue;
        }
        if s.body.vel.length() < settings.sleep_linear
            && s.body.ang_vel.abs() < settings.sleep_angular
        {
            s.body.sleep_timer += dt;
            if s.body.sleep_timer >= settings.sleep_time {
                s.body.sleep();
            }
        } else {
            s.body.sleep_timer = 0.0;
        }
    }

    drop(terrain_guard);
    let mut touching = Vec::new();
    for ((a, b), agg) in aggregates {
        let ev = CollisionEvent {
            a: slots[a].entity,
            b: (b != usize::MAX).then(|| slots[b].entity),
            normal: agg.normal.normalize_or_zero(),
            point: agg.point / agg.impulse,
            impulse: agg.impulse,
            speed: agg.speed,
        };
        if ev.speed >= settings.event_speed {
            world.send_event(ev);
        }
        touching.push(ev);
    }
    let bodies = slots.len();
    for s in slots {
        if let Some(mut b) = world.get_mut::<RigidBody>(s.entity) {
            *b = s.body;
        }
    }
    world.resource_mut::<Contacts>().list = touching;
    let mut stats = world.resource_mut::<PhysicsStats>();
    stats.bodies = bodies;
    stats.substeps = n;
    stats.contacts = contact_count;
}

fn world_circle(s: &Slot, c: &Circle) -> Vec2 {
    s.body.pos + c.offset.rotate(s.body.angle)
}

/// Find everything that might touch during this sub-step, waking sleepers that are about to
/// be disturbed.
fn gather(
    slots: &mut [Slot],
    circles: &[Circle],
    terrain: Option<&Terrain>,
    h: f32,
    settings: &PhysicsSettings,
) -> Vec<Candidate> {
    let margin: Vec<f32> = slots.iter().map(|s| s.speed() * h + SLOP).collect();
    let mut out = Vec::new();

    // broadphase: sort-and-sweep on x
    let mut order: Vec<usize> = (0..slots.len())
        .filter(|&i| slots[i].has_collider)
        .collect();
    let lo = |i: usize| slots[i].body.pos.x - slots[i].bounding - margin[i];
    let hi = |i: usize| slots[i].body.pos.x + slots[i].bounding + margin[i];
    order.sort_by(|&a, &b| lo(a).total_cmp(&lo(b)).then(a.cmp(&b)));
    let mut pairs = Vec::new();
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if lo(j) > hi(i) {
                break;
            }
            let (a, b) = (i.min(j), i.max(j));
            let (sa, sb) = (&slots[a], &slots[b]);
            if !(sa.active() || sb.active())
                || !Collider::can_collide(sa.layers, sa.mask, sb.layers, sb.mask)
            {
                continue;
            }
            let dy = (sa.body.pos.y - sb.body.pos.y).abs();
            if dy > sa.bounding + sb.bounding + margin[a] + margin[b] {
                continue;
            }
            pairs.push((a, b));
        }
    }
    pairs.sort_unstable();

    for (a, b) in pairs {
        let reach = margin[a] + margin[b];
        let mut any = false;
        for ia in slots[a].circles.0..slots[a].circles.1 {
            let ca = world_circle(&slots[a], &circles[ia]);
            for ib in slots[b].circles.0..slots[b].circles.1 {
                let cb = world_circle(&slots[b], &circles[ib]);
                let d = cb - ca;
                let dist = d.length();
                let gap = dist - circles[ia].radius - circles[ib].radius;
                if gap < reach {
                    let n = if dist > 1e-6 { d / dist } else { Vec2::X };
                    let pa = ca + n * circles[ia].radius;
                    let pb = cb - n * circles[ib].radius;
                    out.push(Candidate {
                        a,
                        circle_a: ia,
                        other: Other::Body {
                            slot: b,
                            circle: ib,
                        },
                        normal: n,
                        gap,
                        point: (pa + pb) * 0.5,
                    });
                    any = true;
                }
            }
        }
        if any {
            // a fast neighbour wakes a sleeper (both directions)
            let wake = settings.sleep_linear * 2.0;
            let rel = (slots[a].body.vel - slots[b].body.vel).length();
            for (x, y) in [(a, b), (b, a)] {
                if slots[x].body.is_sleeping() && slots[y].active() && rel > wake {
                    slots[x].body.wake();
                }
            }
        }
    }

    if let Some(t) = terrain {
        for (i, s) in slots.iter().enumerate() {
            if !s.has_collider || !s.body.is_movable() || s.mask & layers::TERRAIN == 0 {
                continue;
            }
            let range = s.circles.0..s.circles.1;
            for (ci, circle) in circles[range.clone()].iter().enumerate() {
                let ci = range.start + ci;
                let c = world_circle(s, circle);
                let r = circle.radius;
                let reach = r + margin[i];
                let area = Rect::new(
                    (c.x - reach).floor() as i32,
                    (c.y - reach).floor() as i32,
                    (2.0 * reach).ceil() as i32 + 1,
                    (2.0 * reach).ceil() as i32 + 1,
                );
                for tile in area.points() {
                    if !t.is_solid(tile) {
                        continue;
                    }
                    if let Some((n_out, gap, p)) = circle_tile(t, tile, c, r)
                        && gap < margin[i]
                    {
                        out.push(Candidate {
                            a: i,
                            circle_a: ci,
                            other: Other::Tile(tile),
                            normal: -n_out,
                            gap,
                            point: p,
                        });
                    }
                }
            }
        }
    }
    out
}

fn build(
    slots: &[Slot],
    circles: &[Circle],
    terrain: Option<&Terrain>,
    candidates: Vec<Candidate>,
) -> Vec<Constraint> {
    let mut out = Vec::with_capacity(candidates.len());
    for c in candidates {
        let sa = &slots[c.a];
        let (ima, iia) = sa.inv();
        let mut roll = sa.rolling * circles[c.circle_a].radius;
        let (b, imb, iib, rb, mu, e) = match c.other {
            Other::Body { slot, circle } => {
                roll = roll.max(slots[slot].rolling * circles[circle].radius);
                let sb = &slots[slot];
                let (imb, iib) = sb.inv();
                (
                    Some(slot),
                    imb,
                    iib,
                    c.point - sb.body.pos,
                    (sa.friction * sb.friction).sqrt(),
                    sa.restitution.max(sb.restitution),
                )
            }
            Other::Tile(_) => {
                let t = terrain.expect("tile contact without terrain");
                (
                    None,
                    0.0,
                    0.0,
                    Vec2::ZERO,
                    (sa.friction * t.friction).sqrt(),
                    sa.restitution.max(t.restitution),
                )
            }
        };
        if ima + imb == 0.0 {
            continue;
        }
        let ra = c.point - sa.body.pos;
        let n = c.normal;
        let t = n.perp();
        let kn = ima + imb + iia * ra.cross(n).powi(2) + iib * rb.cross(n).powi(2);
        let kt = ima + imb + iia * ra.cross(t).powi(2) + iib * rb.cross(t).powi(2);
        let mut con = Constraint {
            a: c.a,
            b,
            circle_a: c.circle_a,
            other: c.other,
            n,
            ra,
            rb,
            kn,
            kt,
            gap: c.gap,
            vn_pre: 0.0,
            mu,
            e,
            roll,
            jn: 0.0,
            jt: 0.0,
            jr: 0.0,
            point: c.point,
        };
        con.vn_pre = relative_velocity(slots, &con).dot(n);
        out.push(con);
    }
    out
}

fn relative_velocity(slots: &[Slot], c: &Constraint) -> Vec2 {
    let a = &slots[c.a].body;
    let va = a.vel + c.ra.perp() * a.ang_vel;
    let vb = match c.b {
        Some(b) => {
            let b = &slots[b].body;
            b.vel + c.rb.perp() * b.ang_vel
        }
        None => Vec2::ZERO,
    };
    vb - va
}

fn apply(slots: &mut [Slot], c: &Constraint, p: Vec2) {
    let (ima, iia) = slots[c.a].inv();
    let a = &mut slots[c.a].body;
    a.vel -= p * ima;
    a.ang_vel -= c.ra.cross(p) * iia;
    if let Some(b) = c.b {
        let (imb, iib) = slots[b].inv();
        let b = &mut slots[b].body;
        b.vel += p * imb;
        b.ang_vel += c.rb.cross(p) * iib;
    }
}

fn solve_normal(slots: &mut [Slot], c: &mut Constraint, h: f32) {
    let vn = relative_velocity(slots, c).dot(c.n);
    // speculative: a gap may close, but not past contact; overlap is left to projection
    let target = if c.gap > 0.0 { -c.gap / h } else { 0.0 };
    let lambda = (target - vn) / c.kn;
    let new = (c.jn + lambda).max(0.0);
    let dj = new - c.jn;
    c.jn = new;
    apply(slots, c, c.n * dj);
}

fn solve_friction(slots: &mut [Slot], c: &mut Constraint) {
    if c.jn <= 0.0 || c.mu <= 0.0 {
        return;
    }
    let t = c.n.perp();
    let vt = relative_velocity(slots, c).dot(t);
    let max = c.mu * c.jn;
    let new = (c.jt - vt / c.kt).clamp(-max, max);
    let dj = new - c.jt;
    c.jt = new;
    apply(slots, c, t * dj);
}

fn solve_rolling(slots: &mut [Slot], c: &mut Constraint) {
    if c.jn <= 0.0 || c.roll <= 0.0 {
        return;
    }
    let (_, iia) = slots[c.a].inv();
    let (iib, wb) = match c.b {
        Some(b) => (slots[b].inv().1, slots[b].body.ang_vel),
        None => (0.0, 0.0),
    };
    let k = iia + iib;
    if k == 0.0 {
        return;
    }
    let rel = wb - slots[c.a].body.ang_vel;
    let max = c.roll * c.jn;
    let new = (c.jr - rel / k).clamp(-max, max);
    let dj = new - c.jr;
    c.jr = new;
    slots[c.a].body.ang_vel -= dj * iia;
    if let Some(b) = c.b {
        slots[b].body.ang_vel += dj * iib;
    }
}

fn solve_restitution(slots: &mut [Slot], c: &mut Constraint, threshold: f32) {
    if c.e <= 0.0 || c.jn <= 0.0 || c.vn_pre > -threshold {
        return;
    }
    let vn = relative_velocity(slots, c).dot(c.n);
    let lambda = (-c.e * c.vn_pre - vn) / c.kn;
    let new = (c.jn + lambda).max(0.0);
    let dj = new - c.jn;
    c.jn = new;
    apply(slots, c, c.n * dj);
}

fn project(slots: &mut [Slot], circles: &[Circle], terrain: Option<&Terrain>, c: &Constraint) {
    let (ima, _) = slots[c.a].inv();
    let ca = world_circle(&slots[c.a], &circles[c.circle_a]);
    let ra = circles[c.circle_a].radius;
    match c.other {
        Other::Body { slot, circle } => {
            let (imb, _) = slots[slot].inv();
            let total = ima + imb;
            if total == 0.0 {
                return;
            }
            let cb = world_circle(&slots[slot], &circles[circle]);
            let d = cb - ca;
            let dist = d.length();
            let gap = dist - ra - circles[circle].radius;
            if gap >= -SLOP {
                return;
            }
            let n = if dist > 1e-6 { d / dist } else { c.n };
            let corr = n * ((-gap - SLOP) * BETA / total);
            slots[c.a].body.pos -= corr * ima;
            slots[slot].body.pos += corr * imb;
        }
        Other::Tile(tile) => {
            if ima == 0.0 {
                return;
            }
            let Some(t) = terrain else { return };
            if let Some((n_out, gap, _)) = circle_tile(t, tile, ca, ra)
                && gap < -SLOP
            {
                slots[c.a].body.pos += n_out * ((-gap - SLOP) * BETA);
            }
        }
    }
}
