//! Flight sandbox (Cavefall phases 0–2): a rigid-body ship drawn in Braille, flown with held
//! keys. Thrust: w / Up. Rotate: a d / Left Right. Space toggles thrust on terminals without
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
}

struct Player;
#[derive(Default)]
struct Controls {
    thrust_latched: bool,
    thrusting: bool,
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
        .with(' ', Ship::ToggleThrust);
    App::new()
        .with_backend(TerminalBackend::new()?)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_plugin(PhysicsPlugin::default())
        .with_actions(actions)
        .with_resource(Controls::default())
        .with_system(Stage::Startup, |w: &mut World| {
            let size = w.resource::<Viewport>().size;
            let center = Vec2::new(f32::from(size.w), f32::from(size.h) * 2.0);
            w.spawn((
                Player,
                RigidBody::dynamic(1.0, inertia::disc(1.0, 5.0))
                    .at(center)
                    .with_damping(0.15, 3.0),
            ));
        })
        .with_system(Stage::PreUpdate, |w: &mut World| {
            if w.resource::<Input>().just_pressed(KeyCode::Esc) {
                w.send_event(AppExit);
            }
            let acts = w.resource::<ActionState<Ship>>();
            let mut c = w.resource_mut::<Controls>();
            if acts.just_triggered(Ship::ToggleThrust) {
                c.thrust_latched = !c.thrust_latched;
            }
            c.thrusting = c.thrust_latched || acts.held(Ship::Thrust);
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
                    // wrap around the screen (no collisions until phase 3)
                    let p = Vec2::new(b.pos.x.rem_euclid(dw), b.pos.y.rem_euclid(dh));
                    if p != b.pos {
                        b.teleport(p, b.angle);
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
                " speed {speed:5.1}  heading {:4.0}°  thrust {}  input {:?}  [w/↑ thrust · a d rotate · space toggle · esc]",
                body.heading().to_degrees(),
                if thrusting { "ON " } else { "off" },
                mode
            );
            frame.layer(1).text(Point::ZERO, hud, Style::fg(Color::GREY));
        })
        .run()
}
