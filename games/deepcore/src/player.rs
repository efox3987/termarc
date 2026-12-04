//! The player: kinematic movement against the grid (circle collision with sliding and
//! step-up), turning by keys or mouse, doors opened by walking into them.

use termarc::prelude::*;

use crate::level::Level;
use crate::world::{self, Deck, Doors, RADIUS};
use crate::{Controls, Toast};

/// Top speed (units per second).
pub const SPEED: f32 = 4.2;
/// How quickly speed follows the controls (per second).
pub const ACCEL: f32 = 14.0;
/// Turn speed with keys (radians per second).
pub const TURN: f32 = 2.6;
/// Mouse sensitivity (radians per pixel).
pub const MOUSE: f32 = 0.0028;
/// Keyboard look speed (radians per second).
pub const LOOK: f32 = 1.2;
/// How far up or down you can look (radians).
pub const MAX_PITCH: f32 = 0.6;
/// Eye height above the floor.
pub const EYE: f32 = 0.62;
/// Gravity (units per second squared).
pub const GRAVITY: f32 = 9.8;

/// The player (a resource).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Player {
    /// Position on the map.
    pub pos: Vec2,
    /// Feet height.
    pub z: f32,
    /// Vertical speed (falling).
    pub vz: f32,
    /// Heading (radians).
    pub yaw: f32,
    /// Looking up or down (radians).
    pub pitch: f32,
    /// Velocity on the map.
    pub vel: Vec2,
    /// Head-bob phase.
    pub bob: f32,
    /// Eye height after smoothing (steps don't jolt the view).
    pub eye: f32,
    /// Keycards held: red, blue, yellow.
    pub keys: [bool; 3],
    /// Last step's position, heading and eye (for drawing between steps).
    pub prev: (Vec2, f32, f32),
    /// Reached the exit.
    pub exited: bool,
}

impl Player {
    /// At a level's start.
    pub fn at(level: &Level) -> Player {
        let pos = Vec2::new(level.start.x as f32 + 0.5, level.start.y as f32 + 0.5);
        Player {
            pos,
            z: 0.0,
            vz: 0.0,
            yaw: level.facing,
            pitch: 0.0,
            vel: Vec2::ZERO,
            bob: 0.0,
            eye: EYE,
            keys: [false; 3],
            prev: (pos, level.facing, EYE),
            exited: false,
        }
    }

    /// Unit vector of the heading.
    pub fn forward(&self) -> Vec2 {
        Vec2::new(self.yaw.cos(), self.yaw.sin())
    }

    /// The eye height to draw, bob included.
    pub fn eye_z(&self) -> f32 {
        let speed = self.vel.length() / SPEED;
        self.eye + (self.bob.sin() * 0.03 * speed.min(1.0))
    }
}

/// Apply controls for one fixed step (pure: used by the system and by tests).
pub fn advance(
    p: &mut Player,
    c: &mut Controls,
    world: &termarc::render::raycast::WorldData,
    dt: f32,
) -> Vec<Point> {
    p.prev = (p.pos, p.yaw, p.eye_z());
    // turning: keys at a fixed rate, the mouse by what it moved (consumed once)
    p.yaw += c.turn * TURN * dt + c.mouse.0 as f32 * MOUSE;
    p.yaw = p.yaw.rem_euclid(std::f32::consts::TAU);
    p.pitch =
        (p.pitch + c.look * LOOK * dt - c.mouse.1 as f32 * MOUSE).clamp(-MAX_PITCH, MAX_PITCH);
    c.mouse = (0, 0);
    // moving
    let f = p.forward();
    let right = Vec2::new(-f.y, f.x);
    let mut wish = f * c.forward + right * c.strafe;
    if wish.length() > 1.0 {
        wish = wish * (1.0 / wish.length());
    }
    let target = wish * SPEED;
    p.vel = p.vel + (target - p.vel) * (ACCEL * dt).min(1.0);
    let before = p.pos;
    let bumped = world::slide(world, &mut p.pos, p.z, RADIUS, p.vel * dt);
    // a wall took some of the motion: carry on at what was left (sliding keeps the tangent)
    p.vel = (p.pos - before) * (1.0 / dt);
    if p.vel.length() > SPEED * 1.01 {
        p.vel = p.vel * (SPEED / p.vel.length());
    }
    // stepping up and falling
    let floor = world::floor_under(world, p.pos, p.z, RADIUS);
    if floor >= p.z {
        p.z = floor;
        p.vz = 0.0;
    } else {
        p.vz -= GRAVITY * dt;
        p.z = (p.z + p.vz * dt).max(floor);
        if p.z <= floor {
            p.vz = 0.0;
        }
    }
    // the eye follows the feet smoothly
    let target_eye = p.z + EYE;
    p.eye += (target_eye - p.eye) * (15.0 * dt).min(1.0);
    p.bob += p.vel.length() * dt * 7.0;
    bumped
}

/// `FixedUpdate` system.
pub fn step(w: &mut World) {
    let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
    let mut c = *w.resource::<Controls>();
    let mut p = *w.resource::<Player>();
    let bumped = {
        let deck = w.resource::<Deck>();
        deck.world.read(|d| advance(&mut p, &mut c, d, dt))
    };
    // doors you walk into open, if you have their keycard
    let mut message = None;
    {
        let mut doors = w.resource_mut::<Doors>();
        for cell in &bumped {
            if let Some(d) = doors.0.iter_mut().find(|d| d.cell == *cell) {
                match d.key {
                    Some(k) if !p.keys[k as usize] => {
                        message = Some(format!("You need the {} keycard.", k.name()));
                    }
                    _ => {
                        d.opening = true;
                        d.hold = world::DOOR_HOLD;
                    }
                }
            }
        }
    }
    if let Some(m) = message {
        let mut t = w.resource_mut::<Toast>();
        if t.text != m || t.time <= 0.0 {
            t.show(m);
        }
    }
    {
        let deck = w.resource::<Deck>();
        let mut doors = w.resource_mut::<Doors>();
        let (pos, r) = (p.pos, RADIUS);
        world::step_doors(&mut doors, &deck, dt, |cell| {
            let q = Vec2::new(
                pos.x.clamp(cell.x as f32, cell.x as f32 + 1.0),
                pos.y.clamp(cell.y as f32, cell.y as f32 + 1.0),
            );
            (pos - q).length() < r
        });
    }
    // keycards are picked up by walking over them
    let found: Vec<crate::level::Key> = w
        .resource::<Deck>()
        .level
        .things
        .iter()
        .filter_map(|(t, at)| match t {
            crate::level::Thing::Keycard(k) if !p.keys[*k as usize] => {
                let c = Vec2::new(at.x as f32 + 0.5, at.y as f32 + 0.5);
                ((c - p.pos).length() < 0.6).then_some(*k)
            }
            _ => None,
        })
        .collect();
    for k in found {
        p.keys[k as usize] = true;
        w.resource_mut::<Toast>()
            .show(format!("Picked up the {} keycard.", k.name()));
    }
    // the exit
    let here = p.pos.floor_point();
    if !p.exited && w.resource::<Deck>().level.exits.contains(&here) {
        p.exited = true;
        w.resource_mut::<Toast>()
            .show("Deck clear. The lift is coming.");
    }
    {
        let mut t = w.resource_mut::<Toast>();
        t.time = (t.time - dt).max(0.0);
    }
    *w.resource_mut::<Player>() = p;
    *w.resource_mut::<Controls>() = c;
}
