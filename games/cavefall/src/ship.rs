//! The lander: shape, controls, fuel, and the rules for landing and crashing.

use termarc::prelude::*;

use crate::level::Level;

/// Lander constants (dots, seconds).
pub mod tuning {
    /// Gravity (dots/s²): lunar-ish, so there is time to react.
    pub const GRAVITY: f32 = 20.0;
    /// Main engine acceleration (dots/s²) — about 2.25 g.
    pub const THRUST: f32 = 45.0;
    /// Rotation torque.
    pub const TORQUE: f32 = 150.0;
    /// Angular drag: rotation stops quickly when the keys are released.
    pub const SPIN_DAMPING: f32 = 6.0;
    /// Tank size.
    pub const MAX_FUEL: f32 = 100.0;
    /// Fuel per second of thrust (a full tank lasts 12.5 s).
    pub const BURN: f32 = 8.0;
    /// Touchdown faster than this (dots/s) on the feet destroys the ship: an unbraked drop
    /// of about 20 dots (5 rows) is survivable, anything more needs the engine.
    pub const CRASH_SPEED: f32 = 28.0;
    /// Any hull contact faster than this destroys the ship.
    pub const HULL_CRASH_SPEED: f32 = 9.0;
    /// Safe landing: speed below this...
    pub const LAND_SPEED: f32 = 1.5;
    /// ...and tilt below this (radians, ≈ 20°)...
    pub const LAND_TILT: f32 = 0.35;
    /// ...held for this long.
    pub const LAND_TIME: f32 = 0.4;
    /// Leaning more than this (≈ 34°) while touching rock for [`TIP_TIME`] tips the ship over.
    /// (Between [`LAND_TILT`] and this, a ship leaning on rock can still thrust free.)
    pub const TIP_ANGLE: f32 = 0.6;
    /// See [`TIP_ANGLE`].
    pub const TIP_TIME: f32 = 0.4;
}

/// Hull circle (body-local).
pub const HULL: (Vec2, f32) = (Vec2::new(0.0, -1.0), 3.0);
/// Foot circles (body-local).
pub const FEET: [(Vec2, f32); 2] = [(Vec2::new(-3.5, 3.5), 0.8), (Vec2::new(3.5, 3.5), 0.8)];
/// Distance from the ship's centre down to the bottom of its feet.
pub const FOOT_DEPTH: f32 = 4.3;
/// Outline for drawing (body-local, nose up).
pub const OUTLINE: [Vec2; 7] = [
    Vec2::new(0.0, -5.0),
    Vec2::new(2.5, -1.0),
    Vec2::new(2.0, 2.0),
    Vec2::new(3.5, 4.0),
    Vec2::new(-3.5, 4.0),
    Vec2::new(-2.0, 2.0),
    Vec2::new(-2.5, -1.0),
];

/// The player's ship.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ship {
    /// Fuel left.
    pub fuel: f32,
    /// Engine firing this step.
    pub thrusting: bool,
    /// Seconds the landing conditions have held.
    pub settle: f32,
    /// Seconds spent tipped over against rock.
    pub tipped: f32,
    /// The pad the ship has landed on (until it lifts off).
    pub landed_on: Option<usize>,
    /// Rescued miners aboard.
    pub passengers: u32,
    /// Mining charges left.
    pub charges: u32,
}

impl Default for Ship {
    fn default() -> Self {
        Ship {
            fuel: tuning::MAX_FUEL,
            thrusting: false,
            settle: 0.0,
            tipped: 0.0,
            landed_on: None,
            passengers: 0,
            charges: crate::charges::MAX_CHARGES,
        }
    }
}

/// The ship's rigid body and collider.
pub fn body_at(pos: Vec2) -> (RigidBody, Collider) {
    (
        RigidBody::dynamic(1.0, inertia::disc(1.0, 4.0))
            .at(pos)
            .with_damping(0.05, tuning::SPIN_DAMPING),
        Collider::compound(vec![
            Circle::new(HULL.0, HULL.1),
            Circle::new(FEET[0].0, FEET[0].1),
            Circle::new(FEET[1].0, FEET[1].1),
        ])
        .with_restitution(0.15)
        .with_friction(0.9),
    )
}

/// Pilot input for this frame (a resource, set from keys).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    /// Main engine.
    pub thrust: bool,
    /// Rotate anticlockwise.
    pub left: bool,
    /// Rotate clockwise.
    pub right: bool,
    /// Engine latched on (toggle mode for terminals without key releases).
    pub latched: bool,
}

/// `FixedUpdate`, before physics: engine and rotation.
pub fn fly(world: &mut World) {
    let c = *world.resource::<Controls>();
    let dt = world.resource::<Time>().fixed_delta.as_secs_f32();
    let burn = world
        .get_resource::<crate::level::Level>()
        .map_or(1.0, |l| {
            crate::progress::Difficulty::for_cave(l.number).burn
        });
    for (body, ship) in world.query::<(&mut RigidBody, &mut Ship)>().iter() {
        ship.thrusting = (c.thrust || c.latched) && ship.fuel > 0.0;
        let load = crate::rescue::load_factor(ship.passengers);
        if ship.thrusting {
            ship.fuel = (ship.fuel - tuning::BURN * burn * dt).max(0.0);
            let nose = body.dir_to_world(Vec2::new(0.0, -1.0));
            body.apply_force(nose * (tuning::THRUST * load));
        }
        match (c.left, c.right) {
            (true, false) => body.apply_torque(-tuning::TORQUE * load),
            (false, true) => body.apply_torque(tuning::TORQUE * load),
            _ => {}
        }
    }
}

/// What happened to the ship this step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// Nothing decisive (flying, or still resting after a landing was reported).
    Flying,
    /// Just came to rest upright (reported once per touchdown); on pad `Some(i)` or bare rock.
    Landed(Option<usize>),
    /// Destroyed.
    Crashed(CrashCause, f32),
}

/// Why the ship was destroyed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashCause {
    /// Came down too fast.
    HardLanding,
    /// Hit rock with the hull.
    HullImpact,
    /// Fell over.
    TippedOver,
    /// Crushed by falling rubble.
    Rubble,
    /// Too close to its own mining charge.
    OwnBlast,
}

impl CrashCause {
    /// For the crash screen.
    pub fn describe(self) -> &'static str {
        match self {
            CrashCause::HardLanding => "came down too hard",
            CrashCause::HullImpact => "hull struck rock",
            CrashCause::TippedOver => "tipped over",
            CrashCause::Rubble => "crushed by falling rock",
            CrashCause::OwnBlast => "caught in its own blast",
        }
    }
}

/// Whether a circle is within `slack` dots of rock.
pub fn touches_rock(t: &Terrain, center: Vec2, radius: f32, slack: f32) -> bool {
    let reach = radius + slack;
    let area = Rect::new(
        (center.x - reach).floor() as i32,
        (center.y - reach).floor() as i32,
        (2.0 * reach).ceil() as i32 + 1,
        (2.0 * reach).ceil() as i32 + 1,
    );
    area.points().filter(|p| t.is_solid(*p)).any(|p| {
        let closest = Vec2::new(
            center.x.clamp(p.x as f32, p.x as f32 + 1.0),
            center.y.clamp(p.y as f32, p.y as f32 + 1.0),
        );
        closest.distance(center) < reach
    })
}

/// Judge one fixed step: impacts (from this step's collision events involving the ship),
/// tipping, and coming to rest. Updates the ship's timers.
pub fn judge(
    body: &RigidBody,
    ship: &mut Ship,
    hits: &[CollisionEvent],
    terrain: &Terrain,
    level: &Level,
    dt: f32,
) -> Outcome {
    for hit in hits {
        let local = body.to_local(hit.point);
        let hull = local.y < 2.0;
        if hit.b.is_some() && hit.speed > tuning::HULL_CRASH_SPEED {
            return Outcome::Crashed(CrashCause::Rubble, hit.speed);
        }
        if hit.speed > tuning::CRASH_SPEED {
            return Outcome::Crashed(CrashCause::HardLanding, hit.speed);
        }
        if hull && hit.speed > tuning::HULL_CRASH_SPEED {
            return Outcome::Crashed(CrashCause::HullImpact, hit.speed);
        }
    }
    let feet: Vec<Vec2> = FEET.iter().map(|(o, _)| body.to_world(*o)).collect();
    let feet_down = feet
        .iter()
        .all(|f| touches_rock(terrain, *f, FEET[0].1, 0.3));
    let any_contact = feet
        .iter()
        .any(|f| touches_rock(terrain, *f, FEET[0].1, 0.3))
        || touches_rock(terrain, body.to_world(HULL.0), HULL.1, 0.3);
    let tilt = body.heading().abs();

    if any_contact && tilt > tuning::TIP_ANGLE {
        ship.tipped += dt;
        if ship.tipped >= tuning::TIP_TIME {
            return Outcome::Crashed(CrashCause::TippedOver, 0.0);
        }
    } else {
        ship.tipped = 0.0;
    }

    if !any_contact {
        ship.landed_on = None;
    }
    let resting = feet_down
        && body.vel.length() < tuning::LAND_SPEED
        && body.ang_vel.abs() < 0.5
        && tilt < tuning::LAND_TILT;
    if !resting {
        ship.settle = 0.0;
        return Outcome::Flying;
    }
    // report a landing once per touchdown: the step the conditions have held long enough
    let before = ship.settle;
    ship.settle += dt;
    if before >= tuning::LAND_TIME || ship.settle < tuning::LAND_TIME {
        return Outcome::Flying;
    }
    let pad = level.pads.iter().position(|pad| {
        feet.iter()
            .all(|f| pad.covers_x(f.x) && (f.y + FEET[0].1 - pad.top as f32).abs() < 1.5)
    });
    Outcome::Landed(pad)
}
