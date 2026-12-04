//! Skeletal animation:
//! - **Skeletons:** joints with parents, rest transforms and inverse bind matrices.
//! - **Clips:** keyframed translation, rotation and scale channels, with step, linear and
//!   cubic interpolation (glTF's rules), plus named events at times.
//! - **Poses:** per-joint local transforms, blended, optionally per joint (masks), and turned
//!   into skin matrices.
//! - **[`Animator`]:** a state machine of clips and 1D blend spaces, with crossfades, events
//!   crossed each step, and root motion.
//! - **[`BakedAnim`]:** skin matrices precomputed per frame, so thousands of instances share
//!   one upload and animate by frame index (crowds).
//!
//! Skinned vertices are `Σ wᵢ · Sᵢ · v` with `Sᵢ = global(jointᵢ) · inverse_bind(jointᵢ)`:
//! the blended matrix first, then the vertex, in the same order on the CPU and the GPU.

use std::collections::HashMap;
use std::sync::Arc;

use crate::{Mat4, Quat, Vec3};

/// A local transform: translation, rotation, scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// Translation.
    pub t: Vec3,
    /// Rotation.
    pub r: Quat,
    /// Scale.
    pub s: Vec3,
}

impl Default for Transform {
    fn default() -> Transform {
        Transform::IDENTITY
    }
}

impl Transform {
    /// No change.
    pub const IDENTITY: Transform = Transform {
        t: Vec3::ZERO,
        r: Quat::IDENTITY,
        s: Vec3::ONE,
    };

    /// A translation.
    pub fn at(t: Vec3) -> Transform {
        Transform {
            t,
            ..Transform::IDENTITY
        }
    }

    /// As a matrix (scale, then rotate, then translate).
    pub fn matrix(&self) -> Mat4 {
        Mat4::trs(self.t, self.r, self.s)
    }

    /// Between `self` (w = 0) and `o` (w = 1): lerp, shortest-path slerp, lerp.
    pub fn lerp(&self, o: &Transform, w: f32) -> Transform {
        Transform {
            t: self.t.lerp(o.t, w),
            r: self.r.slerp(o.r, w),
            s: self.s.lerp(o.s, w),
        }
    }
}

/// One joint.
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    /// Name (for lookups and masks).
    pub name: String,
    /// Parent, always earlier in the skeleton.
    pub parent: Option<usize>,
    /// Local transform at rest.
    pub rest: Transform,
    /// Model space → this joint's space, at bind time.
    pub inverse_bind: Mat4,
}

/// A joint hierarchy. Immutable; share it with `Arc`.
#[derive(Debug)]
pub struct Skeleton {
    id: u64,
    /// Joints, parents before children.
    pub joints: Vec<Joint>,
}

impl Skeleton {
    /// A skeleton. Joints whose parent isn't earlier in the list become roots.
    pub fn new(mut joints: Vec<Joint>) -> Arc<Skeleton> {
        for (i, j) in joints.iter_mut().enumerate() {
            if j.parent.is_some_and(|p| p >= i) {
                j.parent = None;
            }
        }
        Arc::new(Skeleton {
            id: crate::next_id(),
            joints,
        })
    }

    /// A skeleton whose inverse bind matrices are those of its rest pose.
    pub fn from_rest(joints: Vec<(String, Option<usize>, Transform)>) -> Arc<Skeleton> {
        let mut js: Vec<Joint> = joints
            .into_iter()
            .map(|(name, parent, rest)| Joint {
                name,
                parent,
                rest,
                inverse_bind: Mat4::IDENTITY,
            })
            .collect();
        let mut global: Vec<Mat4> = Vec::with_capacity(js.len());
        for (i, j) in js.iter_mut().enumerate() {
            let local = j.rest.matrix();
            let g = match j.parent.filter(|&p| p < i) {
                Some(p) => global[p] * local,
                None => local,
            };
            global.push(g);
            j.inverse_bind = g.inverse();
        }
        Skeleton::new(js)
    }

    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Joints.
    pub fn len(&self) -> usize {
        self.joints.len()
    }

    /// Whether there are no joints.
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    /// The joint called `name`.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// The rest pose.
    pub fn rest_pose(&self) -> Pose {
        Pose {
            local: self.joints.iter().map(|j| j.rest).collect(),
        }
    }

    /// A per-joint mask: 1 for `joint` and everything under it, else 0 (e.g. an upper-body
    /// layer from the spine).
    pub fn mask_below(&self, joint: usize) -> Vec<f32> {
        let mut m = vec![0.0; self.len()];
        for i in 0..self.len() {
            let under = i == joint || self.joints[i].parent.is_some_and(|p| m[p] > 0.0);
            if under {
                m[i] = 1.0;
            }
        }
        m
    }
}

/// Local transforms of every joint.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// Per joint.
    pub local: Vec<Transform>,
}

impl Pose {
    /// Model-space joint matrices into `out`.
    pub fn globals_into(&self, skel: &Skeleton, out: &mut Vec<Mat4>) {
        out.clear();
        for (i, j) in skel.joints.iter().enumerate() {
            let local = self.local.get(i).unwrap_or(&j.rest).matrix();
            let g = match j.parent {
                Some(p) => out[p] * local,
                None => local,
            };
            out.push(g);
        }
    }

    /// Model-space joint matrices.
    pub fn globals(&self, skel: &Skeleton) -> Vec<Mat4> {
        let mut v = Vec::new();
        self.globals_into(skel, &mut v);
        v
    }

    /// Skin matrices (global × inverse bind) into `out`.
    pub fn skin_into(&self, skel: &Skeleton, out: &mut Vec<Mat4>) {
        self.globals_into(skel, out);
        for (m, j) in out.iter_mut().zip(&skel.joints) {
            *m = *m * j.inverse_bind;
        }
    }

    /// Skin matrices, shareable with an instance.
    pub fn skin(&self, skel: &Skeleton) -> Arc<[Mat4]> {
        let mut v = Vec::new();
        self.skin_into(skel, &mut v);
        v.into()
    }

    /// Move toward `o` by `w` (0 keeps `self`, 1 becomes `o`), scaled per joint by `mask`.
    pub fn blend(&mut self, o: &Pose, w: f32, mask: Option<&[f32]>) {
        for (i, (a, b)) in self.local.iter_mut().zip(&o.local).enumerate() {
            let k = w * mask.map_or(1.0, |m| m.get(i).copied().unwrap_or(0.0));
            if k >= 1.0 {
                *a = *b;
            } else if k > 0.0 {
                *a = a.lerp(b, k);
            }
        }
    }
}

/// How a channel interpolates between keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interp {
    /// Hold each key until the next.
    Step,
    /// Linear (rotations: shortest-path slerp).
    Linear,
    /// Hermite with per-key tangents (values come in threes: in-tangent, value,
    /// out-tangent).
    Cubic,
}

/// The keyed values of a channel.
#[derive(Clone, Debug, PartialEq)]
pub enum Values {
    /// Translations.
    Translation(Vec<Vec3>),
    /// Rotations.
    Rotation(Vec<Quat>),
    /// Scales.
    Scale(Vec<Vec3>),
}

/// One animated property of one joint.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// The joint.
    pub joint: usize,
    /// Interpolation.
    pub interp: Interp,
    /// Key times (seconds, increasing).
    pub times: Vec<f32>,
    /// Key values (three per key for [`Interp::Cubic`]).
    pub values: Values,
}

/// A named moment in a clip (a footstep, a hit window opening, invincibility starting).
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// When (seconds).
    pub time: f32,
    /// What.
    pub name: String,
}

/// An animation. Immutable; share it with `Arc`.
#[derive(Debug)]
pub struct Clip {
    id: u64,
    /// Name.
    pub name: String,
    /// Length (seconds): the last key of any channel.
    pub duration: f32,
    /// Channels.
    pub channels: Vec<Channel>,
    /// Events, by time.
    pub events: Vec<Event>,
}

fn key_span(times: &[f32], t: f32) -> (usize, usize, f32) {
    let n = times.len();
    if n == 1 || t <= times[0] {
        return (0, 0, 0.0);
    }
    if t >= times[n - 1] {
        return (n - 1, n - 1, 0.0);
    }
    let k = times.partition_point(|&x| x <= t) - 1;
    let dt = times[k + 1] - times[k];
    let f = if dt > 0.0 { (t - times[k]) / dt } else { 0.0 };
    (k, k + 1, f)
}

fn hermite<T>(v0: T, b0: T, v1: T, a1: T, f: f32, dt: f32) -> T
where
    T: std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>,
{
    let (f2, f3) = (f * f, f * f * f);
    v0 * (2.0 * f3 - 3.0 * f2 + 1.0)
        + b0 * ((f3 - 2.0 * f2 + f) * dt)
        + v1 * (-2.0 * f3 + 3.0 * f2)
        + a1 * ((f3 - f2) * dt)
}

impl std::ops::Mul<f32> for QuatV {
    type Output = QuatV;
    fn mul(self, k: f32) -> QuatV {
        QuatV(Quat::new(
            self.0.x * k,
            self.0.y * k,
            self.0.z * k,
            self.0.w * k,
        ))
    }
}

impl std::ops::Add for QuatV {
    type Output = QuatV;
    fn add(self, o: QuatV) -> QuatV {
        QuatV(Quat::new(
            self.0.x + o.0.x,
            self.0.y + o.0.y,
            self.0.z + o.0.z,
            self.0.w + o.0.w,
        ))
    }
}

/// A quaternion as a plain 4-vector, for Hermite curves.
#[derive(Clone, Copy)]
struct QuatV(Quat);

impl Clip {
    /// A clip; its duration is the last key time, and events are sorted.
    pub fn new(
        name: impl Into<String>,
        channels: Vec<Channel>,
        mut events: Vec<Event>,
    ) -> Arc<Clip> {
        let duration = channels
            .iter()
            .filter_map(|c| c.times.last().copied())
            .fold(0.0f32, f32::max);
        events.sort_by(|a, b| a.time.total_cmp(&b.time));
        Arc::new(Clip {
            id: crate::next_id(),
            name: name.into(),
            duration,
            channels,
            events,
        })
    }

    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Write the clip's values at `t` into `pose` (joints it doesn't animate are untouched).
    pub fn sample_into(&self, t: f32, pose: &mut Pose) {
        for c in &self.channels {
            if c.times.is_empty() || c.joint >= pose.local.len() {
                continue;
            }
            let (a, b, f) = key_span(&c.times, t);
            let dt = c.times[b] - c.times[a];
            let tr = &mut pose.local[c.joint];
            match (&c.values, c.interp) {
                (Values::Translation(v), Interp::Cubic) | (Values::Scale(v), Interp::Cubic) => {
                    let (Some(v0), Some(b0), Some(v1), Some(a1)) = (
                        v.get(3 * a + 1),
                        v.get(3 * a + 2),
                        v.get(3 * b + 1),
                        v.get(3 * b),
                    ) else {
                        continue;
                    };
                    let x = hermite(*v0, *b0, *v1, *a1, f, dt);
                    if matches!(c.values, Values::Translation(_)) {
                        tr.t = x;
                    } else {
                        tr.s = x;
                    }
                }
                (Values::Rotation(v), Interp::Cubic) => {
                    let (Some(v0), Some(b0), Some(v1), Some(a1)) = (
                        v.get(3 * a + 1),
                        v.get(3 * a + 2),
                        v.get(3 * b + 1),
                        v.get(3 * b),
                    ) else {
                        continue;
                    };
                    tr.r = hermite(QuatV(*v0), QuatV(*b0), QuatV(*v1), QuatV(*a1), f, dt)
                        .0
                        .normalize();
                }
                (vals, interp) => {
                    let f = if interp == Interp::Step { 0.0 } else { f };
                    match vals {
                        Values::Translation(v) => {
                            if let (Some(x), Some(y)) = (v.get(a), v.get(b)) {
                                tr.t = x.lerp(*y, f);
                            }
                        }
                        Values::Scale(v) => {
                            if let (Some(x), Some(y)) = (v.get(a), v.get(b)) {
                                tr.s = x.lerp(*y, f);
                            }
                        }
                        Values::Rotation(v) => {
                            if let (Some(x), Some(y)) = (v.get(a), v.get(b)) {
                                tr.r = x.slerp(*y, f).normalize();
                            }
                        }
                    }
                }
            }
        }
    }

    /// The pose at `t`, starting from the rest pose of `skel`.
    pub fn sample(&self, skel: &Skeleton, t: f32) -> Pose {
        let mut p = skel.rest_pose();
        self.sample_into(t, &mut p);
        p
    }

    /// A clip from functions of time, sampled at `fps` over `duration`: one linear rotation
    /// channel per entry of `rotations`, and optionally the root joint's translation. For
    /// procedural motion.
    pub fn from_fn(
        name: &str,
        duration: f32,
        fps: f32,
        rotations: &[(usize, &dyn Fn(f32) -> Quat)],
        translation: Option<(usize, &dyn Fn(f32) -> Vec3)>,
        events: Vec<Event>,
    ) -> Arc<Clip> {
        let n = (duration * fps).ceil().max(1.0) as usize;
        let times: Vec<f32> = (0..=n).map(|i| duration * i as f32 / n as f32).collect();
        let mut channels: Vec<Channel> = rotations
            .iter()
            .map(|(j, f)| Channel {
                joint: *j,
                interp: Interp::Linear,
                times: times.clone(),
                values: Values::Rotation(times.iter().map(|&t| f(t)).collect()),
            })
            .collect();
        if let Some((j, f)) = translation {
            channels.push(Channel {
                joint: j,
                interp: Interp::Linear,
                times: times.clone(),
                values: Values::Translation(times.iter().map(|&t| f(t)).collect()),
            });
        }
        Clip::new(name, channels, events)
    }

    /// The events in the time interval from `a` to `b`: `(a, b]`, or `[a, b]` when
    /// `inclusive_start`.
    fn events_between(&self, a: f32, b: f32, inclusive_start: bool, out: &mut Vec<String>) {
        for e in &self.events {
            let after = if inclusive_start {
                e.time >= a
            } else {
                e.time > a
            };
            if after && e.time <= b {
                out.push(e.name.clone());
            }
        }
    }

    /// The translation of `joint` at `t` (for root motion).
    fn translation_at(&self, joint: usize, t: f32, rest: Vec3) -> Vec3 {
        let mut p = Pose {
            local: vec![Transform::at(rest); joint + 1],
        };
        for c in &self.channels {
            if c.joint == joint && matches!(c.values, Values::Translation(_)) {
                let one = Clip {
                    id: 0,
                    name: String::new(),
                    duration: self.duration,
                    channels: vec![c.clone()],
                    events: Vec::new(),
                };
                one.sample_into(t, &mut p);
            }
        }
        p.local[joint].t
    }
}

/// Skin matrices baked per frame for whole clips: instances of a crowd share one upload and
/// animate by picking a frame. Immutable; share it with `Arc`.
#[derive(Debug)]
pub struct BakedAnim {
    id: u64,
    /// The skeleton.
    pub skeleton: Arc<Skeleton>,
    /// Joints per frame.
    pub joints: usize,
    /// Per clip: its name, frames per second, first frame, frame count, and whether it
    /// loops.
    pub clips: Vec<BakedClip>,
    /// `joints` skin matrices per frame, frames back to back.
    pub matrices: Vec<Mat4>,
}

/// One baked clip.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedClip {
    /// Name.
    pub name: String,
    /// Frames per second.
    pub fps: f32,
    /// First frame.
    pub first: u32,
    /// Frames.
    pub count: u32,
    /// Loops (else holds its last frame).
    pub looping: bool,
}

impl BakedAnim {
    /// Bake `clips` (clip, frames per second, loops) for `skeleton`.
    pub fn bake(skeleton: &Arc<Skeleton>, clips: &[(&Arc<Clip>, f32, bool)]) -> Arc<BakedAnim> {
        let mut matrices = Vec::new();
        let mut out = Vec::new();
        let mut scratch = Vec::new();
        for (clip, fps, looping) in clips {
            let fps = fps.max(1.0);
            // looping clips skip the last frame (it equals the first)
            let span = clip.duration * fps;
            let count = if *looping {
                span.round().max(1.0) as u32
            } else {
                span.round() as u32 + 1
            };
            let first = (matrices.len() / skeleton.len().max(1)) as u32;
            for f in 0..count {
                let pose = clip.sample(skeleton, f as f32 / fps);
                pose.skin_into(skeleton, &mut scratch);
                matrices.extend_from_slice(&scratch);
            }
            out.push(BakedClip {
                name: clip.name.clone(),
                fps,
                first,
                count,
                looping: *looping,
            });
        }
        Arc::new(BakedAnim {
            id: crate::next_id(),
            skeleton: skeleton.clone(),
            joints: skeleton.len(),
            clips: out,
            matrices,
        })
    }

    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Frames in total.
    pub fn frames(&self) -> u32 {
        (self.matrices.len() / self.joints.max(1)) as u32
    }

    /// The clip called `name`.
    pub fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    /// The frame of clip `clip` at `time` seconds (the nearest; looping clips wrap).
    pub fn frame(&self, clip: usize, time: f32) -> u32 {
        let Some(c) = self.clips.get(clip) else {
            return 0;
        };
        let f = (time.max(0.0) * c.fps).round() as u32;
        let f = if c.looping {
            f % c.count
        } else {
            f.min(c.count - 1)
        };
        c.first + f
    }

    /// The skin matrices of a frame.
    pub fn matrices(&self, frame: u32) -> &[Mat4] {
        let f = (frame.min(self.frames().saturating_sub(1))) as usize;
        &self.matrices[f * self.joints..(f + 1) * self.joints]
    }
}

/// What an [`Animator`] state plays.
#[derive(Clone, Debug)]
pub enum Motion {
    /// One clip.
    Clip(Arc<Clip>),
    /// Clips placed along a parameter (e.g. speed: idle 0, walk 1.4, run 4.5), the two
    /// nearest blended and kept in step by phase.
    Blend1D {
        /// The parameter's name.
        param: String,
        /// (parameter value, clip), by value.
        points: Vec<(f32, Arc<Clip>)>,
    },
}

/// A named state.
#[derive(Clone, Debug)]
pub struct State {
    /// Name.
    pub name: String,
    /// What plays.
    pub motion: Motion,
    /// Loops (else holds the last frame and reports [`Step::finished`]).
    pub looping: bool,
    /// Playback rate.
    pub speed: f32,
}

#[derive(Clone, Debug)]
struct Playing {
    state: usize,
    /// Normalised (0..1) for blend spaces, seconds for clips.
    time: f32,
    fresh: bool,
}

/// What one [`Animator::advance`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    /// Events of the current state crossed this step, in order.
    pub events: Vec<String>,
    /// Root translation this step (in the root joint's parent space) when root motion is
    /// on.
    pub root_motion: Vec3,
    /// A non-looping state reached its end this step.
    pub finished: bool,
}

/// A state machine of clips and blend spaces with crossfades, events and root motion.
#[derive(Clone, Debug)]
pub struct Animator {
    skeleton: Arc<Skeleton>,
    states: Vec<State>,
    by_name: HashMap<String, usize>,
    params: HashMap<String, f32>,
    current: Playing,
    /// The state fading out, and the fade's elapsed and total time.
    fading: Option<(Playing, f32, f32)>,
    root: Option<usize>,
    pose: Pose,
    scratch: Pose,
}

impl Animator {
    /// An animator over `states`, starting in the first.
    pub fn new(skeleton: Arc<Skeleton>, states: Vec<State>) -> Animator {
        let by_name = states
            .iter()
            .enumerate()
            .map(|(i, s)| (s.name.clone(), i))
            .collect();
        let pose = skeleton.rest_pose();
        let mut a = Animator {
            skeleton,
            states,
            by_name,
            params: HashMap::new(),
            current: Playing {
                state: 0,
                time: 0.0,
                fresh: true,
            },
            fading: None,
            root: None,
            scratch: pose.clone(),
            pose,
        };
        a.evaluate();
        a
    }

    /// Extract root motion from `joint`: its horizontal (x, y) movement is reported by
    /// [`Animator::advance`] and removed from the pose, so the game moves the character.
    pub fn with_root_motion(mut self, joint: usize) -> Animator {
        self.root = Some(joint);
        self.evaluate();
        self
    }

    /// Set a blend-space parameter.
    pub fn set(&mut self, param: &str, value: f32) {
        self.params.insert(param.to_string(), value);
    }

    /// The current state's name.
    pub fn state(&self) -> &str {
        &self.states[self.current.state].name
    }

    /// Time in the current state (seconds; for blend spaces, the phase × the blended
    /// duration).
    pub fn time(&self) -> f32 {
        match &self.states[self.current.state].motion {
            Motion::Clip(_) => self.current.time,
            Motion::Blend1D { .. } => self.current.time * self.duration(self.current.state),
        }
    }

    /// Switch to `state`, crossfading over `fade` seconds (0 cuts). Re-entering the current
    /// state restarts it. Unknown names are ignored (returns false).
    pub fn play(&mut self, state: &str, fade: f32) -> bool {
        let Some(&s) = self.by_name.get(state) else {
            return false;
        };
        let old = std::mem::replace(
            &mut self.current,
            Playing {
                state: s,
                time: 0.0,
                fresh: true,
            },
        );
        self.fading = (fade > 0.0).then_some((old, 0.0, fade));
        self.evaluate();
        true
    }

    /// The pose now.
    pub fn pose(&self) -> &Pose {
        &self.pose
    }

    /// The skeleton.
    pub fn skeleton(&self) -> &Arc<Skeleton> {
        &self.skeleton
    }

    fn param(&self, name: &str) -> f32 {
        self.params.get(name).copied().unwrap_or(0.0)
    }

    /// Two clips and the weight of the second, for a blend space at its parameter.
    fn blend_pick(&self, param: &str, points: &[(f32, Arc<Clip>)]) -> (usize, usize, f32) {
        let x = self.param(param);
        let n = points.len();
        if n == 0 {
            return (0, 0, 0.0);
        }
        if x <= points[0].0 {
            return (0, 0, 0.0);
        }
        if x >= points[n - 1].0 {
            return (n - 1, n - 1, 0.0);
        }
        let k = points.partition_point(|p| p.0 <= x) - 1;
        let w = (x - points[k].0) / (points[k + 1].0 - points[k].0).max(1e-6);
        (k, k + 1, w)
    }

    fn duration(&self, state: usize) -> f32 {
        match &self.states[state].motion {
            Motion::Clip(c) => c.duration,
            Motion::Blend1D { param, points } => {
                let (a, b, w) = self.blend_pick(param, points);
                let (da, db) = (
                    points.get(a).map_or(0.0, |p| p.1.duration),
                    points.get(b).map_or(0.0, |p| p.1.duration),
                );
                da + (db - da) * w
            }
        }
    }

    fn sample_state(&self, p: &Playing, out: &mut Pose) {
        out.local.clone_from(&self.skeleton.rest_pose().local);
        match &self.states[p.state].motion {
            Motion::Clip(c) => c.sample_into(p.time, out),
            Motion::Blend1D { param, points } => {
                let (a, b, w) = self.blend_pick(param, points);
                let Some(pa) = points.get(a) else { return };
                pa.1.sample_into(p.time * pa.1.duration, out);
                if b != a && w > 0.0 {
                    let mut other = self.skeleton.rest_pose();
                    let pb = &points[b].1;
                    pb.sample_into(p.time * pb.duration, &mut other);
                    out.blend(&other, w, None);
                }
            }
        }
    }

    fn evaluate(&mut self) {
        let mut pose = std::mem::replace(&mut self.pose, Pose { local: Vec::new() });
        self.sample_state(&self.current, &mut pose);
        if let Some((old, elapsed, total)) = &self.fading {
            let mut from = std::mem::replace(&mut self.scratch, Pose { local: Vec::new() });
            self.sample_state(old, &mut from);
            // fade from the old pose to the new one, smoothly
            let x = (elapsed / total).clamp(0.0, 1.0);
            let w = x * x * (3.0 - 2.0 * x);
            from.blend(&pose, w, None);
            std::mem::swap(&mut pose, &mut from);
            self.scratch = from;
        }
        if let Some(r) = self.root
            && let Some(t) = pose.local.get_mut(r)
        {
            let rest = self.skeleton.joints[r].rest.t;
            t.t.x = rest.x;
            t.t.y = rest.y;
        }
        self.pose = pose;
    }

    /// Advance by `dt` seconds: move time, cross events, measure root motion, update the
    /// pose.
    pub fn advance(&mut self, dt: f32) -> Step {
        let mut step = Step::default();
        let dt = dt.max(0.0);
        let s = self.current.state;
        let st = &self.states[s];
        let (looping, speed) = (st.looping, st.speed);
        let duration = self.duration(s);
        // in seconds of the state's (blended) clip
        let before = self.time();
        let mut after = before + dt * speed;
        let wrapped = looping && duration > 0.0 && after >= duration;
        if wrapped {
            after %= duration;
        } else if !looping && after >= duration {
            if before < duration || self.current.fresh {
                step.finished = true;
            }
            after = duration;
        }
        // events: from the clip (or the heavier clip of a blend), at clip-local times
        let (clip, scale) = match &st.motion {
            Motion::Clip(c) => (Some(c.clone()), 1.0),
            Motion::Blend1D { param, points } => {
                let (a, b, w) = self.blend_pick(param, points);
                let k = if w > 0.5 { b } else { a };
                points.get(k).map_or((None, 1.0), |p| {
                    (Some(p.1.clone()), p.1.duration / duration.max(1e-6))
                })
            }
        };
        if let Some(c) = &clip {
            let fresh = self.current.fresh;
            let (b, a) = (before * scale, after * scale);
            if wrapped {
                c.events_between(b, c.duration, fresh, &mut step.events);
                c.events_between(0.0, a, true, &mut step.events);
            } else {
                c.events_between(b, a, fresh, &mut step.events);
            }
            if let Some(r) = self.root {
                let rest = self.skeleton.joints[r].rest.t;
                let at = |t: f32| c.translation_at(r, t, rest);
                let mut d = if wrapped {
                    (at(c.duration) - at(b)) + (at(a) - at(0.0))
                } else {
                    at(a) - at(b)
                };
                d.z = 0.0;
                step.root_motion = d;
            }
        }
        self.current.fresh = false;
        self.current.time = match &st.motion {
            Motion::Clip(_) => after,
            Motion::Blend1D { .. } => {
                if duration > 0.0 {
                    after / duration
                } else {
                    0.0
                }
            }
        };
        if let Some((old_state, old_time)) = self.fading.as_ref().map(|f| (f.0.state, f.0.time)) {
            // the old state keeps moving while it fades out
            let os = &self.states[old_state];
            let d = self.duration(old_state).max(1e-6);
            let (adv, end) = match &os.motion {
                Motion::Clip(_) => (dt * os.speed, d),
                Motion::Blend1D { .. } => (dt * os.speed / d, 1.0),
            };
            let t = if os.looping {
                (old_time + adv) % end
            } else {
                (old_time + adv).min(end)
            };
            if let Some((old, elapsed, total)) = &mut self.fading {
                old.time = t;
                *elapsed += dt;
                if *elapsed >= *total {
                    self.fading = None;
                }
            }
        }
        self.evaluate();
        step
    }
}

/// How an instance is posed.
#[derive(Clone, Debug, Default)]
pub enum Skinning {
    /// Not skinned (or drawn in its bind pose).
    #[default]
    None,
    /// Its own skin matrices (the player, bosses).
    Pose(Arc<[Mat4]>),
    /// A frame of a baked animation (crowds).
    Baked {
        /// The bake.
        anim: Arc<BakedAnim>,
        /// The frame.
        frame: u32,
    },
}

impl PartialEq for Skinning {
    fn eq(&self, o: &Skinning) -> bool {
        match (self, o) {
            (Skinning::None, Skinning::None) => true,
            (Skinning::Pose(a), Skinning::Pose(b)) => Arc::ptr_eq(a, b) || a[..] == b[..],
            (Skinning::Baked { anim: a, frame: f }, Skinning::Baked { anim: b, frame: g }) => {
                a.id() == b.id() && f == g
            }
            _ => false,
        }
    }
}

impl Skinning {
    /// The skin matrices, if any.
    pub fn matrices(&self) -> Option<&[Mat4]> {
        match self {
            Skinning::None => None,
            Skinning::Pose(m) => Some(m),
            Skinning::Baked { anim, frame } => Some(anim.matrices(*frame)),
        }
    }
}
