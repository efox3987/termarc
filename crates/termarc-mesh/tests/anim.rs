//! Skeletal animation: sampling, blending, the animator's events, crossfades and root
//! motion, baked crowds, skinned bounds, and LOD.
#![allow(missing_docs)]

use std::sync::Arc;

use proptest::prelude::*;
use termarc_mesh::anim::{Animator, Channel, Clip, Interp, Motion, State, Transform, Values};
use termarc_mesh::lod::{LodChain, simplify};
use termarc_mesh::raster::render;
use termarc_mesh::rig::{self, joint};
use termarc_mesh::{
    BakedAnim, Camera3, Color, Instance, Mat4, Material, Quat, Scene3D, Skinning, Vec3,
    bounding_sphere, skin_matrix,
};

fn states(h: &rig::Humanoid) -> Vec<State> {
    let c = |n: &str| h.clip(n).unwrap().clone();
    vec![
        State {
            name: "move".into(),
            motion: Motion::Blend1D {
                param: "speed".into(),
                points: vec![(0.0, c("idle")), (1.4, c("walk")), (4.5, c("run"))],
            },
            looping: true,
            speed: 1.0,
        },
        State {
            name: "roll".into(),
            motion: Motion::Clip(c("roll")),
            looping: false,
            speed: 1.0,
        },
        State {
            name: "walk".into(),
            motion: Motion::Clip(c("walk")),
            looping: true,
            speed: 1.0,
        },
    ]
}

fn max_rot_diff(a: &termarc_mesh::Pose, b: &termarc_mesh::Pose) -> f32 {
    a.local
        .iter()
        .zip(&b.local)
        .map(|(x, y)| 2.0 * x.r.dot(y.r).abs().min(1.0).acos())
        .fold(0.0, f32::max)
}

#[test]
fn linear_step_and_out_of_range_sampling() {
    let ch = |interp| Channel {
        joint: 0,
        interp,
        times: vec![1.0, 2.0],
        values: Values::Translation(vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)]),
    };
    let skel = termarc_mesh::Skeleton::from_rest(vec![("a".into(), None, Transform::IDENTITY)]);
    let lin = Clip::new("l", vec![ch(Interp::Linear)], vec![]);
    let step = Clip::new("s", vec![ch(Interp::Step)], vec![]);
    assert_eq!(lin.duration, 2.0);
    assert_eq!(lin.sample(&skel, 1.5).local[0].t.x, 1.0);
    assert_eq!(step.sample(&skel, 1.99).local[0].t.x, 0.0);
    assert_eq!(step.sample(&skel, 2.0).local[0].t.x, 2.0);
    // before the first key and after the last: held
    assert_eq!(lin.sample(&skel, -5.0).local[0].t.x, 0.0);
    assert_eq!(lin.sample(&skel, 9.0).local[0].t.x, 2.0);
    // rotations take the short way round
    let q = Clip::new(
        "q",
        vec![Channel {
            joint: 0,
            interp: Interp::Linear,
            times: vec![0.0, 1.0],
            values: Values::Rotation(vec![
                Quat::from_axis_angle(Vec3::Z, 0.1), // the rotation by −0.1 rad, negated (the same rotation, the far way round)
                Quat::new(0.0, 0.0, (0.05f32).sin(), -(0.05f32).cos()),
            ]),
        }],
        vec![],
    );
    let mid = q.sample(&skel, 0.5).local[0].r;
    assert!(
        mid.rotate(Vec3::X).y.abs() < 1e-4,
        "halfway between ±0.1 rad is 0"
    );
}

#[test]
fn blending_is_exact_at_the_ends_and_masks_limit_it() {
    let h = rig::humanoid();
    let a = h.clip("walk").unwrap().sample(&h.skeleton, 0.2);
    let b = h.clip("run").unwrap().sample(&h.skeleton, 0.4);
    let mut x = a.clone();
    x.blend(&b, 0.0, None);
    assert_eq!(x, a);
    x.blend(&b, 1.0, None);
    assert_eq!(x, b);
    // an upper-body mask from the chest leaves the legs alone
    let mask = h.skeleton.mask_below(joint::CHEST);
    let mut y = a.clone();
    y.blend(&b, 1.0, Some(&mask));
    assert_eq!(y.local[joint::L_THIGH], a.local[joint::L_THIGH]);
    assert_eq!(y.local[joint::R_ARM], b.local[joint::R_ARM]);
}

#[test]
fn the_rest_pose_skins_to_the_bind_mesh() {
    let h = rig::humanoid();
    let m = h.skeleton.rest_pose().skin(&h.skeleton);
    for (i, v) in h.mesh.vertices.iter().enumerate() {
        let p = skin_matrix(&m, h.mesh.joints[i], h.mesh.weights[i]).transform_point(v.pos);
        assert!((p - v.pos).length() < 1e-5);
    }
    // and draws the same as a rigid copy
    let cam = Camera3 {
        pos: Vec3::new(-3.0, 0.0, 1.0),
        ..Default::default()
    };
    let mut skinned = Scene3D::new(cam);
    skinned.instances.push(
        Instance::new(
            h.mesh.clone(),
            Material::color(Color::WHITE),
            Mat4::IDENTITY,
        )
        .posed(Skinning::Pose(m)),
    );
    let mut rigid = Scene3D::new(cam);
    rigid.add(&h.mesh, Material::color(Color::WHITE), Mat4::IDENTITY);
    let (a, b) = (render(&skinned, 48, 48), render(&rigid, 48, 48));
    let differ = a
        .iter()
        .zip(&b)
        .filter(|(x, y)| (0..3).any(|c| (x[c] - y[c]).abs() > 1e-4))
        .count();
    assert!(differ <= 2, "{differ} pixels differ");
}

#[test]
fn events_fire_once_per_crossing_including_wraps() {
    let h = rig::humanoid();
    let mut a = Animator::new(h.skeleton.clone(), states(&h));
    a.play("walk", 0.0);
    // 3 s of walking at 60 Hz: two footsteps a second
    let mut steps = 0;
    for _ in 0..180 {
        steps += a
            .advance(1.0 / 60.0)
            .events
            .iter()
            .filter(|e| *e == "footstep")
            .count();
    }
    assert_eq!(steps, 6);
    // one big step crossing a wrap still reports both
    a.play("walk", 0.0);
    let s = a.advance(1.1);
    assert_eq!(s.events, ["footstep", "footstep"]);
}

#[test]
fn the_roll_reports_its_invincibility_frames_and_root_motion() {
    let h = rig::humanoid();
    let mut a = Animator::new(h.skeleton.clone(), states(&h)).with_root_motion(joint::HIPS);
    a.play("roll", 0.0);
    let (mut on, mut off, mut done) = (None, None, None);
    let mut travelled = Vec3::ZERO;
    for f in 1..=40 {
        let s = a.advance(1.0 / 60.0);
        travelled += s.root_motion;
        for e in &s.events {
            match e.as_str() {
                "iframes_on" => on = Some(f),
                "iframes_off" => off = Some(f),
                _ => {}
            }
        }
        if s.finished {
            done.get_or_insert(f);
        }
        // the hips stay over the character's position: the game moves it
        let hips = a.pose().local[joint::HIPS].t;
        assert!(hips.x.abs() < 1e-6 && hips.y.abs() < 1e-6);
    }
    // events at times 4/60 and 16/60 are crossed on frames 4 and 16
    assert_eq!((on, off), (Some(4), Some(16)));
    assert_eq!(done, Some(27));
    assert!(
        (travelled.x - 3.2).abs() < 1e-3 && travelled.z == 0.0,
        "{travelled:?}"
    );
}

#[test]
fn crossfades_never_pop() {
    let h = rig::humanoid();
    let mut a = Animator::new(h.skeleton.clone(), states(&h));
    a.set("speed", 4.5);
    for _ in 0..20 {
        a.advance(1.0 / 60.0);
    }
    let mut prev = a.pose().clone();
    a.play("roll", 0.15);
    let mut worst = max_rot_diff(&prev, a.pose());
    for _ in 0..30 {
        a.advance(1.0 / 60.0);
        worst = worst.max(max_rot_diff(&prev, a.pose()));
        prev = a.pose().clone();
    }
    // the roll turns the hips a full circle in 27 frames (~0.5 rad a frame at its peak);
    // no frame jumps by much more, and the switch itself is smooth
    assert!(worst < 0.6, "largest per-frame joint turn {worst} rad");
    let mut b = Animator::new(h.skeleton.clone(), states(&h));
    b.set("speed", 4.5);
    b.advance(0.2);
    let before = b.pose().clone();
    b.play("walk", 0.25);
    assert!(
        max_rot_diff(&before, b.pose()) < 1e-5,
        "a fade starts exactly where it was"
    );
}

#[test]
fn blend_spaces_match_their_clips_at_the_points_and_stay_in_step() {
    let h = rig::humanoid();
    let mut a = Animator::new(h.skeleton.clone(), states(&h));
    a.set("speed", 1.4);
    a.advance(0.3);
    let want = h.clip("walk").unwrap().sample(&h.skeleton, 0.3);
    assert!(max_rot_diff(a.pose(), &want) < 1e-4);
    // between walk and run the cycle length is blended, and the pose changes smoothly
    // with speed
    a.set("speed", 3.0);
    a.advance(0.0);
    let p0 = a.pose().clone();
    a.set("speed", 3.01);
    a.advance(0.0);
    assert!(max_rot_diff(&p0, a.pose()) < 0.05);
}

#[test]
fn baked_frames_are_the_sampled_poses() {
    let h = rig::humanoid();
    let walk = h.clip("walk").unwrap();
    let roll = h.clip("roll").unwrap();
    let bake = BakedAnim::bake(&h.skeleton, &[(walk, 30.0, true), (roll, 60.0, false)]);
    assert_eq!(
        bake.clips[0].count, 30,
        "a looping 1 s clip at 30 fps, last frame = first"
    );
    assert_eq!(bake.clips[1].count, 28, "27 frames of roll, both ends");
    for t in [0.0, 0.1, 0.5, 0.97] {
        let f = bake.frame(0, t);
        let want = walk
            .sample(&h.skeleton, ((t * 30.0).round() % 30.0) / 30.0)
            .skin(&h.skeleton);
        assert_eq!(bake.matrices(f), &want[..]);
    }
    assert_eq!(bake.frame(0, 1.0), bake.frame(0, 0.0), "loops");
    assert_eq!(
        bake.frame(1, 5.0),
        bake.clips[1].first + 27,
        "holds its last frame"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// A posed figure's bounding sphere holds every skinned vertex.
    #[test]
    fn skinned_bounds_hold_every_vertex(clip in 0usize..6, t in 0f32..2.0, yaw in -3.1f32..3.1, s in 0.5f32..2.0) {
        let h = rig::humanoid();
        let c = &h.clips[clip];
        let m = c.sample(&h.skeleton, t).skin(&h.skeleton);
        let at = Mat4::trs(Vec3::new(1.0, -2.0, 0.5), Quat::from_axis_angle(Vec3::Z, yaw), Vec3::splat(s));
        let inst = Instance::new(h.mesh.clone(), Material::default(), at).posed(Skinning::Pose(m.clone()));
        let (centre, r) = bounding_sphere(&inst);
        for (i, v) in h.mesh.vertices.iter().enumerate() {
            let p = at.transform_point(skin_matrix(&m, h.mesh.joints[i], h.mesh.weights[i]).transform_point(v.pos));
            prop_assert!((p - centre).length() <= r + 1e-4);
        }
    }

    /// Animator time never runs backward or past a non-looping end, whatever the steps.
    #[test]
    fn animator_time_is_monotonic(steps in proptest::collection::vec(0f32..0.2, 1..60)) {
        let h = rig::humanoid();
        let mut a = Animator::new(h.skeleton.clone(), states(&h));
        a.play("roll", 0.0);
        let mut last = 0.0;
        for dt in steps {
            a.advance(dt);
            prop_assert!(a.time() >= last && a.time() <= 0.45 + 1e-6);
            last = a.time();
        }
    }
}

#[test]
fn lods_are_coarser_keep_the_shape_and_keep_skins() {
    let h = rig::humanoid();
    let low = simplify(&h.mesh, 0.15);
    assert!(
        low.triangles() * 2 < h.mesh.triangles(),
        "{} vs {}",
        low.triangles(),
        h.mesh.triangles()
    );
    assert!(low.is_skinned());
    let (a, b) = (h.mesh.bounds, low.bounds);
    assert!(
        (a.0 - b.0).length() < 0.2 && (a.1 - b.1).length() < 0.2,
        "{a:?} {b:?}"
    );
    let chain = LodChain::build(&h.mesh, 10.0, &[(0.05, 30.0), (0.12, f32::INFINITY)]);
    assert!(Arc::ptr_eq(chain.pick(3.0), &h.mesh));
    assert!(chain.pick(20.0).triangles() > chain.pick(100.0).triangles());
    // the low mesh still animates
    let m = h
        .clip("run")
        .unwrap()
        .sample(&h.skeleton, 0.1)
        .skin(&h.skeleton);
    let inst =
        Instance::new(low.clone(), Material::default(), Mat4::IDENTITY).posed(Skinning::Pose(m));
    assert!(inst.skin_matrices().is_some());
}
