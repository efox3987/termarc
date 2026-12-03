//! Flight sandbox (Cavefall phases 0–6): a rigid-body ship drawn in Braille, flown with held
//! keys through a destructible cave, landing on the pad. Thrust: w / Up. Rotate: a d /
//! Left Right. f fires a mining charge along the nose (it blasts the first rock it hits).
//! Space toggles thrust on terminals without key-release reporting. Esc quits.
//! Run: `cargo run -p termarc --example flight [-- --record FILE | --replay FILE [--speed X]]`
#![allow(missing_docs)]

use termarc::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Ship {
    Thrust,
    Left,
    Right,
    ToggleThrust,
    Blast,
}

struct Player;

/// Particle effects and the event reader that feeds them.
struct Fx {
    debris: ParticleSpec,
    sparks: ParticleSpec,
    impacts: EventReader<CollisionEvent>,
}
#[derive(Default)]
struct Controls {
    thrust_latched: bool,
    thrusting: bool,
    last_impact: f32,
}

const THRUST: f32 = 90.0; // dots/s² for mass 1
const SPIN: f32 = 60.0; // torque
/// Ship outline in body-local dots, nose pointing up (-y).
const HULL: [Vec2; 4] = [
    Vec2::new(0.0, -6.0),
    Vec2::new(4.0, 4.0),
    Vec2::new(0.0, 2.0),
    Vec2::new(-4.0, 4.0),
];

fn main() -> termarc::Result<()> {
    let actions = ActionMap::new()
        .with('w', Ship::Thrust)
        .with(KeyCode::Up, Ship::Thrust)
        .with('a', Ship::Left)
        .with(KeyCode::Left, Ship::Left)
        .with('d', Ship::Right)
        .with(KeyCode::Right, Ship::Right)
        .with(' ', Ship::ToggleThrust)
        .with('f', Ship::Blast);
    let mut app = App::new()
        .with_backend(TerminalBackend::new()?)
        .checksum(|w| {
            let mut h = StateHash::new().u64(w.resource::<Terrain>().solid_count() as u64);
            for b in w.query::<&RigidBody>().with::<Player>().iter() {
                h = h.f32(b.pos.x).f32(b.pos.y).f32(b.angle);
            }
            h.finish()
        });
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
    };
    if let Some(path) = arg("--replay") {
        let speed = arg("--speed").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        app = app.replay(
            Recording::load(path)?,
            ReplayOptions {
                speed,
                ..Default::default()
            },
        );
    } else if let Some(path) = arg("--record") {
        app = app.record_to(path);
    }
    app
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_plugin(PhysicsPlugin::default())
        .with_plugin(DestructionPlugin::default())
        .with_plugin(ParticlePlugin::new(4_000).with_solid(|t: &Terrain, p| t.is_solid(p)))
        .with_actions(actions)
        .with_resource(Controls::default())
        .with_system(Stage::Startup, |w: &mut World| {
            let size = w.resource::<Viewport>().size;
            let (dw, dh) = (i32::from(size.w) * 2, i32::from(size.h) * 4);
            w.insert_resource(cave(dw, dh));
            let (fire, dust, sparks) = {
                let mut p = w.resource_mut::<Particles>();
                (p.add_ramp(ColorRamp::fire()), p.add_ramp(ColorRamp::dust()), p.add_ramp(ColorRamp::sparks()))
            };
            let exhaust = ParticleSpec::new(fire)
                .speed(30.0..55.0)
                .life(0.25..0.6)
                .inherit(1.0)
                .drag(1.0)
                .jitter(0.8)
                .on_hit(OnHit::Bounce(0.3));
            w.insert_resource(Fx {
                debris: ParticleSpec::new(dust)
                    .speed(15.0..60.0)
                    .life(0.8..1.8)
                    .gravity(1.0)
                    .drag(0.5)
                    .on_hit(OnHit::Bounce(0.35)),
                sparks: ParticleSpec::new(sparks)
                    .speed(20.0..70.0)
                    .life(0.2..0.5)
                    .gravity(0.5)
                    .on_hit(OnHit::Bounce(0.5)),
                impacts: EventReader::default(),
            });
            w.spawn((
                Emitter::new(exhaust, 150.0),
                Player,
                RigidBody::dynamic(1.0, inertia::disc(1.0, 5.0))
                    .at(spawn_point(dw, dh))
                    .with_damping(0.15, 3.0),
                Collider::compound(vec![
                    Circle::new(Vec2::new(0.0, -1.0), 3.0),
                    Circle::new(Vec2::new(-3.5, 3.5), 0.8),
                    Circle::new(Vec2::new(3.5, 3.5), 0.8),
                ])
                .with_restitution(0.3)
                .with_friction(0.8),
            ));
        })
        .with_system(Stage::PreUpdate, |w: &mut World| {
            if w.resource::<Input>().just_pressed(KeyCode::Esc) {
                w.send_event(AppExit);
            }
            let hits: Vec<CollisionEvent> = {
                let mut fx = w.resource_mut::<Fx>();
                fx.impacts.read(&w.resource::<Events<CollisionEvent>>()).copied().collect()
            };
            let hardest = hits.iter().map(|e| e.speed).fold(0.0f32, f32::max);
            {
                let fx = w.resource::<Fx>();
                let mut p = w.resource_mut::<Particles>();
                for hit in hits.iter().filter(|h| h.speed > 8.0) {
                    let spec = fx.sparks.clone().cone(hit.normal.angle(), 1.2);
                    p.burst(&spec, (hit.speed / 3.0) as usize, hit.point, Vec2::ZERO);
                }
            }
            let acts = w.resource::<ActionState<Ship>>();
            let mut c = w.resource_mut::<Controls>();
            if hardest > 0.0 {
                c.last_impact = hardest;
            }
            if acts.just_triggered(Ship::ToggleThrust) {
                c.thrust_latched = !c.thrust_latched;
            }
            c.thrusting = c.thrust_latched || acts.held(Ship::Thrust);
            let fire = acts.just_triggered(Ship::Blast);
            drop((acts, c));
            if fire {
                let b = *w.query::<&RigidBody>().with::<Player>().single().expect("ship");
                // a mining charge: travels along the nose until it hits rock
                let dir = b.dir_to_world(Vec2::new(0.0, -1.0));
                let start = b.to_world(Vec2::new(0.0, -7.0));
                let hit = (0..160)
                    .map(|i| start + dir * (i as f32 * 0.5))
                    .find(|p| w.resource::<Terrain>().is_solid_at(*p));
                if let Some(at) = hit {
                    let carved = blast(w, at, 5.0, 40.0).carved;
                    let spec = w.resource::<Fx>().debris.clone();
                    let mut p = w.resource_mut::<Particles>();
                    for tile in carved {
                        p.burst(&spec, 4, Vec2::from(tile) + Vec2::new(0.5, 0.5), Vec2::ZERO);
                    }
                }
            }
        })
        .with_system(
            Stage::FixedUpdate,
            (|w: &mut World| {
                let thrusting = w.resource::<Controls>().thrusting;
                let acts = w.resource::<ActionState<Ship>>();
                let size = w.resource::<Viewport>().size;
                let (dw, dh) = (f32::from(size.w) * 2.0, f32::from(size.h) * 4.0);
                for b in w.query::<&mut RigidBody>().with::<Player>().iter() {
                    if thrusting {
                        let nose = b.dir_to_world(Vec2::new(0.0, -1.0));
                        b.apply_force(nose * THRUST);
                    }
                    if acts.held(Ship::Left) {
                        b.apply_torque(-SPIN);
                    }
                    if acts.held(Ship::Right) {
                        b.apply_torque(SPIN);
                    }
                    // flew out of the cave: start over
                    if !(0.0..dw).contains(&b.pos.x) || !(0.0..dh).contains(&b.pos.y) {
                        b.teleport(spawn_point(dw as i32, dh as i32), 0.0);
                        b.vel = Vec2::ZERO;
                        b.ang_vel = 0.0;
                    }
                }
            })
            .before(PHYSICS),
        )
        .with_system(
            Stage::FixedUpdate,
            // exhaust leaves the tail, opposite the nose, while thrusting
            (|w: &mut World| {
                let thrusting = w.resource::<Controls>().thrusting;
                for (b, e) in w.query::<(&RigidBody, &mut Emitter)>().with::<Player>().iter() {
                    e.active = thrusting;
                    e.pos = b.to_world(Vec2::new(0.0, 4.0));
                    e.vel = b.vel;
                    e.spec.angle = b.dir_to_world(Vec2::new(0.0, 1.0)).angle();
                    e.spec.spread = 0.25;
                }
            })
            .after(PHYSICS)
            .before(PARTICLES),
        )
        .with_system(Stage::Render, |w: &mut World| {
            let size = w.resource::<Viewport>().size;
            let alpha = w.resource::<Time>().alpha;
            let thrusting = w.resource::<Controls>().thrusting;
            let mode = w.resource::<Input>().hold_mode();
            let body = *w.query::<&RigidBody>().with::<Player>().single().expect("ship");
            let (pos, angle) = body.interpolated(alpha);
            let mut c = BrailleCanvas::new(size.w, size.h);
            {
                let t = w.resource::<Terrain>();
                for y in 0..t.height() {
                    for x in 0..t.width() {
                        let p = Point::new(x, y);
                        if t.is_solid(p) {
                            let pad = y == pad_y(t.height()) && (x - t.width() / 2).abs() <= 8;
                            c.set(p, if pad { Color::GREEN } else { Color::rgb(140, 110, 80) });
                        }
                    }
                }
            }
            w.resource::<Particles>().draw_braille(&mut c, alpha, Vec2::ZERO);
            for (b, r) in w.query::<(&RigidBody, &Rubble)>().iter() {
                let (pos, angle) = b.interpolated(alpha);
                for t in r.world_tiles(pos, angle) {
                    c.set(t.floor_point(), Color::rgb(180, 150, 110));
                }
            }
            let landed = w
                .query::<Entity>()
                .with::<Player>()
                .single()
                .and_then(|e| w.resource::<Contacts>().terrain_normal(e))
                .is_some()
                && body.vel.length() < 1.0;
            let impact = w.resource::<Controls>().last_impact;
            let pts: Vec<Point> = HULL.iter().map(|v| (pos + v.rotate(angle)).round_point()).collect();
            for i in 0..pts.len() {
                c.line(pts[i], pts[(i + 1) % pts.len()], Color::rgb(220, 230, 255));
            }
            let mut frame = w.resource_mut::<Frame>();
            c.draw(&mut frame.layer(0), Point::ZERO);
            let speed = body.vel.length();
            let hud = format!(
                " speed {speed:5.1}  heading {:4.0}°  thrust {}  {}  last impact {impact:5.1}  input {:?}  [w/↑ thrust · a d rotate · f blast · space toggle · esc]",
                body.heading().to_degrees(),
                if thrusting { "ON " } else { "off" },
                if landed { "LANDED" } else { "flying" },
                mode
            );
            frame.layer(1).text(Point::ZERO, hud, Style::fg(Color::GREY));
        })
        .run()
}

fn pad_y(h: i32) -> i32 {
    h - 12
}

fn spawn_point(w: i32, h: i32) -> Vec2 {
    Vec2::new(w as f32 / 2.0, (h as f32 / 4.0).max(12.0))
}

/// A cave in dots: wavy floor and ceiling, a pillar, and a flat landing pad in the middle.
fn cave(w: i32, h: i32) -> Terrain {
    let mut t = Terrain::new(w, h);
    let pad = pad_y(h);
    for x in 0..w {
        let xf = x as f32;
        let floor = if (x - w / 2).abs() <= 8 {
            pad
        } else {
            pad - 4 + ((xf * 0.11).sin() * 5.0 + (xf * 0.037).cos() * 7.0) as i32
        };
        t.fill(Rect::new(x, floor, 1, h - floor), true);
        let ceiling = 4 + ((xf * 0.07).sin() * 3.0 + 3.0) as i32;
        t.fill(Rect::new(x, 0, 1, ceiling), true);
    }
    t.fill(Rect::new(0, 0, 3, h), true);
    t.fill(Rect::new(w - 3, 0, 3, h), true);
    t.fill(Rect::new(w / 4, 0, 5, h / 2), true); // a stalactite to shoot down
    t
}
