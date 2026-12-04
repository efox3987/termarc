//! A procedural rigged humanoid: a stand-in character until real models are loaded, and a
//! skinned mesh for tests. It's built in termarc's axes (z up, facing +x, left is +y),
//! 1.75 m tall, with 15 joints, weights blended across every joint, and procedural clips:
//!
//! | Clip | Length | Loops | Events |
//! |---|---|---|---|
//! | `idle` | 2.0 s | yes | |
//! | `walk` | 1.0 s | yes | `footstep` ×2 |
//! | `run` | 0.6 s | yes | `footstep` ×2 |
//! | `roll` | 27 frames (0.45 s) | no | `iframes_on` at frame 4, `iframes_off` at frame 16; root motion 3.2 m |
//! | `slide` | 0.8 s | yes | |
//! | `attack` | 0.5 s | no | `hit` at 0.2 s |

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use crate::anim::{Clip, Event, Skeleton, Transform};
use crate::{Mesh, Quat, Vec3, Vertex};

/// Joint indices.
pub mod joint {
    /// Hips (the root; root motion).
    pub const HIPS: usize = 0;
    /// Lower spine.
    pub const SPINE: usize = 1;
    /// Chest.
    pub const CHEST: usize = 2;
    /// Neck.
    pub const NECK: usize = 3;
    /// Head.
    pub const HEAD: usize = 4;
    /// Left upper arm.
    pub const L_ARM: usize = 5;
    /// Left forearm.
    pub const L_FOREARM: usize = 6;
    /// Right upper arm.
    pub const R_ARM: usize = 7;
    /// Right forearm.
    pub const R_FOREARM: usize = 8;
    /// Left thigh.
    pub const L_THIGH: usize = 9;
    /// Left shin.
    pub const L_SHIN: usize = 10;
    /// Left foot.
    pub const L_FOOT: usize = 11;
    /// Right thigh.
    pub const R_THIGH: usize = 12;
    /// Right shin.
    pub const R_SHIN: usize = 13;
    /// Right foot.
    pub const R_FOOT: usize = 14;
}

/// The figure: its skeleton, skinned mesh and clips.
#[derive(Clone, Debug)]
pub struct Humanoid {
    /// The skeleton.
    pub skeleton: Arc<Skeleton>,
    /// The skinned mesh.
    pub mesh: Arc<Mesh>,
    /// Clips, by name.
    pub clips: Vec<Arc<Clip>>,
}

impl Humanoid {
    /// The clip called `name`.
    pub fn clip(&self, name: &str) -> Option<&Arc<Clip>> {
        self.clips.iter().find(|c| c.name == name)
    }
}

/// Rest positions (model space) of every joint.
const JOINTS: [(&str, Option<usize>, [f32; 3]); 15] = [
    ("hips", None, [0.0, 0.0, 0.95]),
    ("spine", Some(0), [0.0, 0.0, 0.15]),
    ("chest", Some(1), [0.0, 0.0, 0.2]),
    ("neck", Some(2), [0.0, 0.0, 0.2]),
    ("head", Some(3), [0.0, 0.0, 0.1]),
    ("l_arm", Some(2), [0.0, 0.21, 0.13]),
    ("l_forearm", Some(5), [0.0, 0.0, -0.3]),
    ("r_arm", Some(2), [0.0, -0.21, 0.13]),
    ("r_forearm", Some(7), [0.0, 0.0, -0.3]),
    ("l_thigh", Some(0), [0.0, 0.1, -0.05]),
    ("l_shin", Some(9), [0.0, 0.0, -0.42]),
    ("l_foot", Some(10), [0.0, 0.0, -0.42]),
    ("r_thigh", Some(0), [0.0, -0.1, -0.05]),
    ("r_shin", Some(12), [0.0, 0.0, -0.42]),
    ("r_foot", Some(13), [0.0, 0.0, -0.42]),
];

fn model_pos(i: usize) -> Vec3 {
    let mut p = Vec3::ZERO;
    let mut j = Some(i);
    while let Some(k) = j {
        let t = JOINTS[k].2;
        p += Vec3::new(t[0], t[1], t[2]);
        j = JOINTS[k].1;
    }
    p
}

/// Weights along a vertical span: a list of (height, joint), blended linearly between
/// neighbours.
fn along(z: f32, stops: &[(f32, usize)]) -> ([u16; 4], [f32; 4]) {
    if z <= stops[0].0 {
        return ([stops[0].1 as u16, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
    }
    for w in stops.windows(2) {
        let ((z0, j0), (z1, j1)) = (w[0], w[1]);
        if z <= z1 {
            let t = ((z - z0) / (z1 - z0)).clamp(0.0, 1.0);
            return ([j0 as u16, j1 as u16, 0, 0], [1.0 - t, t, 0.0, 0.0]);
        }
    }
    let last = stops[stops.len() - 1].1;
    ([last as u16, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])
}

#[derive(Default)]
struct Builder {
    v: Vec<Vertex>,
    i: Vec<u32>,
    j: Vec<[u16; 4]>,
    w: Vec<[f32; 4]>,
}

impl Builder {
    /// A capped vertical tube from `z0` to `z1` around (x, y), radii per end, weighted by
    /// `weight(z)`.
    #[allow(clippy::too_many_arguments)]
    fn tube(
        &mut self,
        x: f32,
        y: f32,
        z0: f32,
        z1: f32,
        r0: f32,
        r1: f32,
        rings: u32,
        weight: &dyn Fn(f32) -> ([u16; 4], [f32; 4]),
    ) {
        let segs = 10u32;
        let base = self.v.len() as u32;
        for r in 0..=rings {
            let f = r as f32 / rings as f32;
            let z = z0 + (z1 - z0) * f;
            let rad = r0 + (r1 - r0) * f;
            for s in 0..=segs {
                let a = TAU * s as f32 / segs as f32;
                let (sa, ca) = a.sin_cos();
                let n = Vec3::new(ca, sa, (r0 - r1) / (z1 - z0)).normalize();
                self.v.push(Vertex {
                    pos: Vec3::new(x + ca * rad, y + sa * rad, z),
                    normal: n,
                    uv: [s as f32 / segs as f32, 1.0 - f],
                });
                let (j, w) = weight(z);
                self.j.push(j);
                self.w.push(w);
            }
        }
        let row = segs + 1;
        for r in 0..rings {
            for s in 0..segs {
                let a = base + r * row + s;
                let b = a + row;
                self.i.extend_from_slice(&[a, a + 1, b + 1, a, b + 1, b]);
            }
        }
        // caps
        for (z, rad, up) in [(z0, r0, false), (z1, r1, true)] {
            let c = self.v.len() as u32;
            let n = if up { Vec3::Z } else { -Vec3::Z };
            self.v.push(Vertex {
                pos: Vec3::new(x, y, z),
                normal: n,
                uv: [0.5, 0.5],
            });
            let (j, w) = weight(z);
            self.j.push(j);
            self.w.push(w);
            for s in 0..=segs {
                let a = TAU * s as f32 / segs as f32;
                let (sa, ca) = a.sin_cos();
                self.v.push(Vertex {
                    pos: Vec3::new(x + ca * rad, y + sa * rad, z),
                    normal: n,
                    uv: [0.5 + ca * 0.5, 0.5 + sa * 0.5],
                });
                self.j.push(j);
                self.w.push(w);
            }
            for s in 0..segs {
                let (a, b) = (c + 1 + s, c + 2 + s);
                if up {
                    self.i.extend_from_slice(&[c, a, b]);
                } else {
                    self.i.extend_from_slice(&[c, b, a]);
                }
            }
        }
    }

    /// A sphere at `c` bound to one joint.
    fn ball(&mut self, c: Vec3, r: f32, j: usize) {
        let src = crate::prims::sphere(r, 12, 8);
        let base = self.v.len() as u32;
        for v in &src.vertices {
            self.v.push(Vertex {
                pos: v.pos + c,
                ..*v
            });
            self.j.push([j as u16, 0, 0, 0]);
            self.w.push([1.0, 0.0, 0.0, 0.0]);
        }
        self.i.extend(src.indices.iter().map(|i| i + base));
    }

    /// A box (half-extents `h`) at `c` bound to one joint.
    fn block(&mut self, c: Vec3, h: Vec3, j: usize) {
        let src = crate::prims::cuboid(h);
        let base = self.v.len() as u32;
        for v in &src.vertices {
            self.v.push(Vertex {
                pos: v.pos + c,
                ..*v
            });
            self.j.push([j as u16, 0, 0, 0]);
            self.w.push([1.0, 0.0, 0.0, 0.0]);
        }
        self.i.extend(src.indices.iter().map(|i| i + base));
    }
}

/// The figure, with its clips.
pub fn humanoid() -> Humanoid {
    use joint::*;
    let skeleton = Skeleton::from_rest(
        JOINTS
            .iter()
            .map(|(n, p, t)| {
                (
                    n.to_string(),
                    *p,
                    Transform::at(Vec3::new(t[0], t[1], t[2])),
                )
            })
            .collect(),
    );
    let z = |j: usize| model_pos(j).z;
    let mut b = Builder::default();
    // torso: hips → spine → chest → neck, blended by height
    let torso = [
        (z(HIPS) - 0.05, HIPS),
        (z(SPINE), SPINE),
        (z(CHEST), CHEST),
        (z(NECK), NECK),
    ];
    b.tube(0.0, 0.0, z(HIPS) - 0.08, z(NECK), 0.16, 0.19, 8, &|h| {
        along(h, &torso)
    });
    b.ball(model_pos(HEAD) + Vec3::new(0.02, 0.0, 0.06), 0.12, HEAD);
    for (arm, fore, side) in [(L_ARM, L_FOREARM, 1.0f32), (R_ARM, R_FOREARM, -1.0)] {
        let p = model_pos(arm);
        let e = model_pos(fore);
        let stops = [
            (e.z - 0.3, fore),
            (e.z - 0.02, fore),
            (e.z + 0.04, arm),
            (p.z, arm),
        ];
        b.tube(
            p.x,
            p.y + side * 0.02,
            e.z - 0.3,
            p.z + 0.02,
            0.04,
            0.055,
            8,
            &|h| along(h, &stops),
        );
    }
    for (thigh, shin, foot) in [(L_THIGH, L_SHIN, L_FOOT), (R_THIGH, R_SHIN, R_FOOT)] {
        let h = model_pos(thigh);
        let k = model_pos(shin);
        let f = model_pos(foot);
        let stops = [
            (f.z, shin),
            (k.z - 0.03, shin),
            (k.z + 0.04, thigh),
            (h.z, thigh),
        ];
        b.tube(h.x, h.y, f.z + 0.02, h.z + 0.04, 0.055, 0.085, 10, &|z| {
            along(z, &stops)
        });
        b.block(
            f + Vec3::new(0.06, 0.0, -0.02),
            Vec3::new(0.12, 0.05, 0.035),
            foot,
        );
    }
    let mesh = Mesh::skinned(b.v, b.i, b.j, b.w, None);
    let clips = clips(&skeleton);
    Humanoid {
        skeleton,
        mesh,
        clips,
    }
}

fn pitch(a: f32) -> Quat {
    // positive tips the bone's lower end backward (−x) and the upper end forward (+x)
    Quat::from_axis_angle(Vec3::Y, a)
}

fn roll(a: f32) -> Quat {
    Quat::from_axis_angle(Vec3::X, a)
}

fn ev(time: f32, name: &str) -> Event {
    Event {
        time,
        name: name.to_string(),
    }
}

/// A gait: legs and arms swinging in counter-phase, knees bending on the back swing.
fn gait(
    skel: &Skeleton,
    name: &str,
    period: f32,
    swing: f32,
    knee: f32,
    lean: f32,
    bob: f32,
) -> Arc<Clip> {
    use joint::*;
    let w = TAU / period;
    let hips = skel.joints[HIPS].rest.t;
    let leg = move |phase: f32| move |t: f32| pitch(-swing * (w * t + phase).sin());
    let shin = move |phase: f32| {
        move |t: f32| pitch(knee * (0.5 - 0.5 * (w * t + phase + 0.6).cos()).max(0.0))
    };
    let arm = move |phase: f32| move |t: f32| pitch(0.8 * swing * (w * t + phase).sin());
    let (ll, rl) = (leg(0.0), leg(PI));
    let (ls, rs) = (shin(0.0), shin(PI));
    let (la, ra) = (arm(0.0), arm(PI));
    let chest = move |_t: f32| pitch(-lean);
    let fore = move |_t: f32| pitch(-0.35 - lean);
    Clip::from_fn(
        name,
        period,
        30.0,
        &[
            (L_THIGH, &ll),
            (R_THIGH, &rl),
            (L_SHIN, &ls),
            (R_SHIN, &rs),
            (L_ARM, &la),
            (R_ARM, &ra),
            (L_FOREARM, &fore),
            (R_FOREARM, &fore),
            (SPINE, &chest),
        ],
        Some((HIPS, &move |t: f32| {
            hips + Vec3::new(0.0, 0.0, -bob * (2.0 * w * t).cos().abs())
        })),
        vec![ev(period * 0.25, "footstep"), ev(period * 0.75, "footstep")],
    )
}

fn clips(skel: &Skeleton) -> Vec<Arc<Clip>> {
    use joint::*;
    let hips = skel.joints[HIPS].rest.t;
    let idle = {
        let breathe = |t: f32| pitch(0.03 * (t * PI).sin());
        let arms = |t: f32| roll(0.04 + 0.02 * (t * PI).sin());
        let arms_r = |t: f32| roll(-0.04 - 0.02 * (t * PI).sin());
        Clip::from_fn(
            "idle",
            2.0,
            15.0,
            &[(CHEST, &breathe), (L_ARM, &arms), (R_ARM, &arms_r)],
            None,
            Vec::new(),
        )
    };
    let walk = gait(skel, "walk", 1.0, 0.45, 0.7, 0.04, 0.03);
    let run = gait(skel, "run", 0.6, 0.85, 1.5, 0.22, 0.07);
    // a forward roll over 27 frames: hips tumble once around y, dropping low mid-roll,
    // travelling 3.2 m; legs and arms tucked
    let roll_clip = {
        let dur = 27.0 / 60.0;
        let tumble = move |t: f32| {
            let x = (t / dur).clamp(0.0, 1.0);
            let s = x * x * (3.0 - 2.0 * x);
            pitch(TAU * s)
        };
        let tuck = move |t: f32| {
            let x = (t / dur).clamp(0.0, 1.0);
            pitch(-1.6 * (PI * x).sin())
        };
        let knees = move |t: f32| {
            let x = (t / dur).clamp(0.0, 1.0);
            pitch(2.2 * (PI * x).sin())
        };
        let arms = move |t: f32| {
            let x = (t / dur).clamp(0.0, 1.0);
            pitch(-1.2 * (PI * x).sin())
        };
        let travel = move |t: f32| {
            let x = (t / dur).clamp(0.0, 1.0);
            hips + Vec3::new(3.2 * x, 0.0, -0.5 * (PI * x).sin())
        };
        Clip::from_fn(
            "roll",
            dur,
            60.0,
            &[
                (HIPS, &tumble),
                (L_THIGH, &tuck),
                (R_THIGH, &tuck),
                (L_SHIN, &knees),
                (R_SHIN, &knees),
                (L_ARM, &arms),
                (R_ARM, &arms),
            ],
            Some((HIPS, &travel)),
            vec![ev(4.0 / 60.0, "iframes_on"), ev(16.0 / 60.0, "iframes_off")],
        )
    };
    let slide = {
        let back = |_t: f32| pitch(0.5);
        let lead = |_t: f32| pitch(-1.3);
        let lead_knee = |_t: f32| pitch(0.15);
        let trail = |_t: f32| pitch(0.2);
        let trail_knee = |_t: f32| pitch(2.1);
        let arm = |t: f32| pitch(-0.6 + 0.05 * (t * TAU / 0.8).sin());
        let low = move |_t: f32| hips + Vec3::new(0.0, 0.0, -0.5);
        Clip::from_fn(
            "slide",
            0.8,
            15.0,
            &[
                (SPINE, &back),
                (L_THIGH, &lead),
                (L_SHIN, &lead_knee),
                (R_THIGH, &trail),
                (R_SHIN, &trail_knee),
                (L_ARM, &arm),
                (R_ARM, &arm),
            ],
            Some((HIPS, &low)),
            Vec::new(),
        )
    };
    let attack = {
        let swing = |t: f32| {
            let x = (t / 0.5).clamp(0.0, 1.0);
            // wind up back, then sweep forward and down
            let a = if x < 0.35 {
                1.8 * (x / 0.35)
            } else {
                1.8 - 3.2 * ((x - 0.35) / 0.65).min(1.0)
            };
            pitch(-a) * roll(-0.4)
        };
        let twist = |t: f32| {
            let x = (t / 0.5).clamp(0.0, 1.0);
            Quat::from_axis_angle(Vec3::Z, 0.5 * (PI * x).sin())
        };
        Clip::from_fn(
            "attack",
            0.5,
            60.0,
            &[(R_ARM, &swing), (CHEST, &twist)],
            None,
            vec![ev(0.2, "hit")],
        )
    };
    vec![idle, walk, run, roll_clip, slide, attack]
}
