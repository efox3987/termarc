//! Flight sandbox (Cavefall phases 0–4): a rigid-body ship drawn in Braille, flown with held
//! keys through a destructible cave, landing on the pad. Thrust: w / Up. Rotate: a d /
//! Left Right. f fires a mining charge along the nose (it blasts the first rock it hits). Space toggles thrust on terminals without
//! key-release reporting. Esc quits.
//! Run: `cargo run -p termarc --example flight`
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
    App::new()
        .with_backend(TerminalBackend::new()?)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_plugin(PhysicsPlugin::default())
        .with_plugin(DestructionPlugin::default())
        .with_actions(actions)
        .with_resource(Controls::default())
        .with_system(Stage::Startup, |w: &mut World| {
            let size = w.resource::<Viewport>().size;
            let (dw, dh) = (i32::from(size.w) * 2, i32::from(size.h) * 4);
            w.insert_resource(cave(dw, dh));
            w.spawn((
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
            let mut reader = EventReader::<CollisionEvent>::default();
            let hardest = reader
                .read(&w.resource::<Events<CollisionEvent>>())
                .map(|e| e.speed)
                .fold(0.0f32, f32::max);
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
                    blast(w, at, 5.0, 40.0);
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
            if thrusting {
                let flame = pos + Vec2::new(0.0, 6.0).rotate(angle);
                c.line((pos + Vec2::new(0.0, 3.0).rotate(angle)).round_point(), flame.round_point(), Color::ORANGE);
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
