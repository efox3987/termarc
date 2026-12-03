//! Rigid bodies and their integration.

use termarc_core::Vec2;

/// How a body participates in the simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    /// Moved by forces, gravity and (later) collisions.
    Dynamic,
    /// Never moves (terrain, landing pads).
    Static,
    /// Moves only by its own velocity, ignoring forces and gravity (moving platforms).
    Kinematic,
}

/// A 2D rigid body. Units: positions in world units (Cavefall uses Braille dots),
/// time in seconds, angles in radians (clockwise on screen, since y points down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidBody {
    /// Dynamic, static or kinematic.
    pub kind: BodyKind,
    /// Centre of mass position.
    pub pos: Vec2,
    /// Orientation. Not wrapped, so interpolation never jumps; see [`RigidBody::heading`].
    pub angle: f32,
    /// Linear velocity (units/s).
    pub vel: Vec2,
    /// Angular velocity (rad/s).
    pub ang_vel: f32,
    /// Linear drag coefficient (1/s): velocity decays as `v / (1 + c·dt)` each step.
    pub linear_damping: f32,
    /// Angular drag coefficient (1/s).
    pub angular_damping: f32,
    /// Multiplier on world gravity (0 = floats).
    pub gravity_scale: f32,
    pub(crate) inv_mass: f32,
    pub(crate) inv_inertia: f32,
    pub(crate) sleeping: bool,
    pub(crate) sleep_timer: f32,
    force: Vec2,
    torque: f32,
    prev_pos: Vec2,
    prev_angle: f32,
}

/// Moments of inertia for common shapes (about the centre of mass).
pub mod inertia {
    /// Solid disc of radius `r`.
    pub fn disc(mass: f32, r: f32) -> f32 {
        0.5 * mass * r * r
    }
    /// Solid rectangle `w`×`h`.
    pub fn rect(mass: f32, w: f32, h: f32) -> f32 {
        mass * (w * w + h * h) / 12.0
    }
}

fn inv(x: f32) -> f32 {
    if x > 0.0 && x.is_finite() {
        1.0 / x
    } else {
        0.0
    }
}

impl RigidBody {
    fn new(kind: BodyKind, inv_mass: f32, inv_inertia: f32) -> Self {
        RigidBody {
            kind,
            pos: Vec2::ZERO,
            angle: 0.0,
            vel: Vec2::ZERO,
            ang_vel: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            gravity_scale: 1.0,
            inv_mass,
            inv_inertia,
            sleeping: false,
            sleep_timer: 0.0,
            force: Vec2::ZERO,
            torque: 0.0,
            prev_pos: Vec2::ZERO,
            prev_angle: 0.0,
        }
    }

    /// A dynamic body. A non-positive `inertia` means it never rotates from torques.
    pub fn dynamic(mass: f32, inertia: f32) -> Self {
        assert!(
            mass > 0.0 && mass.is_finite(),
            "dynamic bodies need a positive finite mass"
        );
        Self::new(BodyKind::Dynamic, 1.0 / mass, inv(inertia))
    }

    /// An immovable body.
    pub fn fixed() -> Self {
        Self::new(BodyKind::Static, 0.0, 0.0)
    }

    /// A body moved only by its velocity.
    pub fn kinematic() -> Self {
        Self::new(BodyKind::Kinematic, 0.0, 0.0)
    }

    /// Builder: place at `pos` (also resets the interpolation history).
    pub fn at(mut self, pos: Vec2) -> Self {
        self.teleport(pos, self.angle);
        self
    }
    /// Builder: orientation.
    pub fn with_angle(mut self, angle: f32) -> Self {
        self.teleport(self.pos, angle);
        self
    }
    /// Builder: initial velocity.
    pub fn with_velocity(mut self, vel: Vec2) -> Self {
        self.vel = vel;
        self
    }
    /// Builder: drag coefficients.
    pub fn with_damping(mut self, linear: f32, angular: f32) -> Self {
        self.linear_damping = linear.max(0.0);
        self.angular_damping = angular.max(0.0);
        self
    }
    /// Builder: gravity multiplier.
    pub fn with_gravity_scale(mut self, scale: f32) -> Self {
        self.gravity_scale = scale;
        self
    }

    /// Mass (`f32::INFINITY` for static/kinematic bodies).
    pub fn mass(&self) -> f32 {
        if self.inv_mass > 0.0 {
            1.0 / self.inv_mass
        } else {
            f32::INFINITY
        }
    }
    /// 1/mass (0 for immovable bodies).
    pub fn inv_mass(&self) -> f32 {
        self.inv_mass
    }
    /// 1/inertia (0 if it can't be rotated by torque).
    pub fn inv_inertia(&self) -> f32 {
        self.inv_inertia
    }

    /// Move instantly, without interpolating from the old position (spawns, respawns).
    pub fn teleport(&mut self, pos: Vec2, angle: f32) {
        self.wake();
        self.pos = pos;
        self.angle = angle;
        self.prev_pos = pos;
        self.prev_angle = angle;
    }

    /// Accumulate a force through the centre of mass for the next step.
    pub fn apply_force(&mut self, f: Vec2) {
        self.wake();
        self.force += f;
    }

    /// Accumulate a force applied at a world-space point (also produces torque).
    pub fn apply_force_at(&mut self, f: Vec2, point: Vec2) {
        self.wake();
        self.force += f;
        self.torque += (point - self.pos).cross(f);
    }

    /// Accumulate a torque for the next step.
    pub fn apply_torque(&mut self, t: f32) {
        self.wake();
        self.torque += t;
    }

    /// Change velocity immediately by `impulse / mass`.
    pub fn apply_impulse(&mut self, impulse: Vec2) {
        if self.kind == BodyKind::Dynamic {
            self.wake();
            self.vel += impulse * self.inv_mass;
        }
    }

    /// An impulse at a world-space point (changes linear and angular velocity).
    pub fn apply_impulse_at(&mut self, impulse: Vec2, point: Vec2) {
        if self.kind == BodyKind::Dynamic {
            self.wake();
            self.vel += impulse * self.inv_mass;
            self.ang_vel += (point - self.pos).cross(impulse) * self.inv_inertia;
        }
    }

    /// Forces accumulated so far this step.
    pub fn pending_force(&self) -> (Vec2, f32) {
        (self.force, self.torque)
    }

    /// Velocity of a world-space point attached to the body.
    pub fn velocity_at(&self, point: Vec2) -> Vec2 {
        self.vel + (point - self.pos).perp() * self.ang_vel
    }

    /// Body-local → world.
    pub fn to_world(&self, local: Vec2) -> Vec2 {
        self.pos + local.rotate(self.angle)
    }

    /// World → body-local.
    pub fn to_local(&self, world: Vec2) -> Vec2 {
        (world - self.pos).rotate(-self.angle)
    }

    /// Direction a body-local vector points in world space (no translation).
    pub fn dir_to_world(&self, local: Vec2) -> Vec2 {
        local.rotate(self.angle)
    }

    /// Angle wrapped to `(-π, π]`.
    pub fn heading(&self) -> f32 {
        let a = self.angle.rem_euclid(std::f32::consts::TAU);
        if a > std::f32::consts::PI {
            a - std::f32::consts::TAU
        } else {
            a
        }
    }

    /// Kinetic energy (linear + angular).
    pub fn kinetic_energy(&self) -> f32 {
        let m = if self.inv_mass > 0.0 {
            1.0 / self.inv_mass
        } else {
            0.0
        };
        let i = if self.inv_inertia > 0.0 {
            1.0 / self.inv_inertia
        } else {
            0.0
        };
        0.5 * m * self.vel.length_sq() + 0.5 * i * self.ang_vel * self.ang_vel
    }

    /// Pose blended between the previous and current fixed step (`alpha` from `Time`), for
    /// smooth drawing at any frame rate.
    pub fn interpolated(&self, alpha: f32) -> (Vec2, f32) {
        let a = alpha.clamp(0.0, 1.0);
        (
            self.prev_pos.lerp(self.pos, a),
            self.prev_angle + (self.angle - self.prev_angle) * a,
        )
    }

    /// Set the velocity and wake the body (writing `vel` directly does not wake it).
    pub fn set_velocity(&mut self, vel: Vec2) {
        self.vel = vel;
        self.wake();
    }

    /// Whether the body is asleep: at rest, skipped by integration until something touches,
    /// pushes or moves it.
    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    /// Wake the body up.
    pub fn wake(&mut self) {
        self.sleeping = false;
        self.sleep_timer = 0.0;
    }

    /// Put a dynamic body to sleep immediately (zeroes its velocity).
    pub fn sleep(&mut self) {
        if self.kind == BodyKind::Dynamic {
            self.sleeping = true;
            self.vel = Vec2::ZERO;
            self.ang_vel = 0.0;
        }
    }

    /// Whether the solver can move this body right now.
    pub(crate) fn is_movable(&self) -> bool {
        self.kind == BodyKind::Dynamic && !self.sleeping
    }

    /// Start a fixed step: remember the pose for interpolation.
    pub(crate) fn begin_step(&mut self) {
        self.prev_pos = self.pos;
        self.prev_angle = self.angle;
    }

    /// Apply accumulated forces, gravity and damping over `h` seconds.
    pub(crate) fn integrate_velocity(&mut self, h: f32, gravity: Vec2, max_speed: f32) {
        match self.kind {
            BodyKind::Static => {
                self.vel = Vec2::ZERO;
                self.ang_vel = 0.0;
            }
            BodyKind::Kinematic => {}
            BodyKind::Dynamic if self.sleeping => {}
            BodyKind::Dynamic => {
                let acc = self.force * self.inv_mass + gravity * self.gravity_scale;
                self.vel += acc * h;
                self.vel /= 1.0 + self.linear_damping * h;
                self.vel = self.vel.clamp_length(max_speed);
                self.ang_vel += self.torque * self.inv_inertia * h;
                self.ang_vel /= 1.0 + self.angular_damping * h;
            }
        }
    }

    /// Move by the current velocity over `h` seconds.
    pub(crate) fn integrate_position(&mut self, h: f32) {
        if self.kind != BodyKind::Static && !self.sleeping {
            self.pos += self.vel * h;
            self.angle += self.ang_vel * h;
        }
    }

    /// Forget accumulated forces (end of a fixed step).
    pub(crate) fn clear_forces(&mut self) {
        self.force = Vec2::ZERO;
        self.torque = 0.0;
    }

    /// Advance one fixed step with semi-implicit (symplectic) Euler: velocities first, then
    /// positions from the new velocities. Clears accumulated forces. (No collisions: the
    /// physics step uses this per sub-step together with the contact solver.)
    pub fn integrate(&mut self, dt: f32, gravity: Vec2, max_speed: f32) {
        self.begin_step();
        self.integrate_velocity(dt, gravity, max_speed);
        self.integrate_position(dt);
        self.clear_forces();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{prop_assert, proptest};

    const DT: f32 = 1.0 / 60.0;
    const G: Vec2 = Vec2::new(0.0, 40.0);
    const MAX: f32 = f32::INFINITY;

    #[test]
    fn projectile_matches_discrete_and_analytic() {
        let v0 = Vec2::new(30.0, -50.0);
        let mut b = RigidBody::dynamic(1.0, 1.0).with_velocity(v0);
        let n = 120;
        for _ in 0..n {
            b.integrate(DT, G, MAX);
        }
        let nf = n as f32;
        // exact closed form of semi-implicit Euler
        let discrete = v0 * (nf * DT) + G * (DT * DT * nf * (nf + 1.0) / 2.0);
        assert!(
            (b.pos - discrete).length() < 1e-3,
            "{:?} vs {:?}",
            b.pos,
            discrete
        );
        // and within the O(dt) bound of the continuous parabola
        let t = nf * DT;
        let analytic = v0 * t + G * (0.5 * t * t);
        assert!((b.pos - analytic).length() <= G.length() * DT * t / 2.0 + 1e-3);
        assert!((b.vel - (v0 + G * t)).length() < 1e-3);
    }

    #[test]
    fn spring_energy_does_not_drift() {
        // symplectic Euler keeps an oscillator's energy bounded over very long runs
        let k = 50.0;
        let mut b = RigidBody::dynamic(2.0, 1.0).at(Vec2::new(10.0, 0.0));
        let energy = |b: &RigidBody| 0.5 * 2.0 * b.vel.length_sq() + 0.5 * k * b.pos.length_sq();
        let e0 = energy(&b);
        let mut max_dev: f32 = 0.0;
        for _ in 0..100_000 {
            b.apply_force(-b.pos * k);
            b.integrate(DT, Vec2::ZERO, MAX);
            max_dev = max_dev.max((energy(&b) - e0).abs() / e0);
        }
        assert!(max_dev < 0.05, "energy deviated by {:.2}%", max_dev * 100.0);
    }

    #[test]
    fn off_centre_force_spins() {
        let mut b = RigidBody::dynamic(1.0, 2.0);
        b.apply_force_at(Vec2::new(0.0, 10.0), Vec2::new(3.0, 0.0)); // torque = 3*10 = 30
        assert_eq!(b.pending_force(), (Vec2::new(0.0, 10.0), 30.0));
        b.integrate(DT, Vec2::ZERO, MAX);
        assert!((b.ang_vel - 30.0 / 2.0 * DT).abs() < 1e-6);
        assert_eq!(
            b.pending_force(),
            (Vec2::ZERO, 0.0),
            "forces cleared after a step"
        );
        let mut c = RigidBody::dynamic(1.0, 2.0);
        c.apply_force_at(Vec2::new(5.0, 0.0), Vec2::new(4.0, 0.0)); // through the centre line
        c.integrate(DT, Vec2::ZERO, MAX);
        assert_eq!(c.ang_vel, 0.0);
    }

    #[test]
    fn impulses() {
        let mut b = RigidBody::dynamic(4.0, 8.0);
        b.apply_impulse(Vec2::new(8.0, 0.0));
        assert_eq!(b.vel, Vec2::new(2.0, 0.0));
        b.apply_impulse_at(Vec2::new(0.0, 4.0), Vec2::new(2.0, 0.0));
        assert_eq!(b.vel, Vec2::new(2.0, 1.0));
        assert_eq!(b.ang_vel, 1.0); // (2*4)/8
        let p = Vec2::new(0.0, 3.0);
        assert_eq!(b.velocity_at(p), Vec2::new(2.0 - 3.0, 1.0));
    }

    #[test]
    fn static_and_kinematic() {
        let mut s = RigidBody::fixed().at(Vec2::new(5.0, 5.0));
        s.apply_force(Vec2::new(1e6, 0.0));
        s.apply_impulse(Vec2::new(1e6, 0.0));
        s.integrate(DT, G, MAX);
        assert_eq!(s.pos, Vec2::new(5.0, 5.0));
        assert_eq!(s.mass(), f32::INFINITY);
        let mut k = RigidBody::kinematic().with_velocity(Vec2::new(60.0, 0.0));
        k.apply_force(Vec2::new(0.0, 1e6));
        k.integrate(DT, G, MAX);
        assert!(
            (k.pos - Vec2::new(1.0, 0.0)).length() < 1e-5,
            "ignores force and gravity"
        );
    }

    #[test]
    fn damping_decays_without_overshoot() {
        let mut b = RigidBody::dynamic(1.0, 1.0)
            .with_velocity(Vec2::new(100.0, 0.0))
            .with_damping(30.0, 30.0);
        b.ang_vel = 10.0;
        let mut last = b.vel.x;
        for _ in 0..600 {
            b.integrate(DT, Vec2::ZERO, MAX);
            assert!(b.vel.x <= last && b.vel.x >= 0.0);
            assert!(b.ang_vel >= 0.0);
            last = b.vel.x;
        }
        assert!(b.vel.x < 1e-3);
    }

    #[test]
    fn max_speed_and_gravity_scale() {
        let mut b = RigidBody::dynamic(1.0, 1.0).with_gravity_scale(0.0);
        b.apply_impulse(Vec2::new(1e5, 0.0));
        b.integrate(DT, G, 200.0);
        assert!((b.vel.length() - 200.0).abs() < 1e-3);
        assert_eq!(b.vel.y, 0.0, "no gravity at scale 0");
    }

    #[test]
    fn frames_and_interpolation() {
        let mut b = RigidBody::dynamic(1.0, 1.0)
            .at(Vec2::new(1.0, 2.0))
            .with_angle(0.5)
            .with_velocity(Vec2::new(60.0, 0.0));
        b.ang_vel = 6.0;
        b.integrate(DT, Vec2::ZERO, MAX);
        assert_eq!(b.interpolated(0.0), (Vec2::new(1.0, 2.0), 0.5));
        assert_eq!(b.interpolated(1.0), (b.pos, b.angle));
        let (mid, a) = b.interpolated(0.5);
        assert!((mid - Vec2::new(1.5, 2.0)).length() < 1e-5 && (a - 0.55).abs() < 1e-5);
        b.teleport(Vec2::ZERO, 0.0);
        assert_eq!(
            b.interpolated(0.3),
            (Vec2::ZERO, 0.0),
            "teleport doesn't smear"
        );
        let local = Vec2::new(0.0, -2.0);
        let w = b
            .at(Vec2::new(5.0, 5.0))
            .with_angle(std::f32::consts::FRAC_PI_2);
        assert!((w.to_world(local) - Vec2::new(7.0, 5.0)).length() < 1e-5);
        assert!((w.to_local(w.to_world(local)) - local).length() < 1e-5);
    }

    #[test]
    fn heading_wraps() {
        let b = RigidBody::fixed().with_angle(3.0 * std::f32::consts::PI);
        assert!((b.heading() - std::f32::consts::PI).abs() < 1e-4);
        let b = RigidBody::fixed().with_angle(-0.5);
        assert!((b.heading() + 0.5).abs() < 1e-6);
    }

    #[test]
    #[should_panic(expected = "positive finite mass")]
    fn zero_mass_dynamic_rejected() {
        RigidBody::dynamic(0.0, 1.0);
    }

    proptest! {
        /// Finite inputs never produce NaN/inf, and the speed cap always holds.
        #[test]
        fn stays_finite(mass in 0.01f32..1e4, inertia in -1.0f32..1e4, fx in -1e6f32..1e6, fy in -1e6f32..1e6,
                        t in -1e6f32..1e6, damp in 0f32..100.0, steps in 1usize..200) {
            let mut b = RigidBody::dynamic(mass, inertia).with_damping(damp, damp);
            for _ in 0..steps {
                b.apply_force(Vec2::new(fx, fy));
                b.apply_torque(t);
                b.integrate(DT, G, 5_000.0);
                prop_assert!(b.pos.is_finite() && b.vel.is_finite() && b.angle.is_finite() && b.ang_vel.is_finite());
                prop_assert!(b.vel.length() <= 5_000.0 * 1.0001);
            }
        }
    }
}
