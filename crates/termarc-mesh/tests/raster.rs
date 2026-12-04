//! The CPU rasterizer: coverage rules, depth, clipping, perspective, shading, determinism.
#![allow(missing_docs)]

use std::f32::consts::FRAC_PI_2;

use proptest::prelude::*;
use termarc_core::{Color, Mat4, Quat, Vec3};
use termarc_mesh::raster::{Target, render, render_into};
use termarc_mesh::{Camera3, Material, Mesh, MeshTexture, Scene3D, Vertex, prims};

/// A camera at the origin looking down +x.
fn cam() -> Camera3 {
    Camera3 {
        pos: Vec3::ZERO,
        fov_y: FRAC_PI_2,
        ..Default::default()
    }
}

fn unlit(c: Color) -> Material {
    Material {
        color: c,
        unlit: true,
        ..Default::default()
    }
}

fn is_sky(scene: &Scene3D, p: [f32; 3]) -> bool {
    let s = termarc_light::linear(scene.sky);
    p == s
}

#[test]
fn a_cube_in_front_is_drawn_centred() {
    let mut s = Scene3D::new(cam());
    s.add(
        &prims::cube(),
        unlit(Color::RED),
        Mat4::translation(Vec3::new(4.0, 0.0, 0.0)),
    );
    let px = render(&s, 64, 64);
    let at = |x: usize, y: usize| px[y * 64 + x];
    assert!(!is_sky(&s, at(32, 32)), "centre covered");
    assert!(is_sky(&s, at(1, 1)), "corner is sky");
    // symmetric: the covered width is the same either side of the centre
    let row: Vec<bool> = (0..64).map(|x| !is_sky(&s, at(x, 32))).collect();
    let left = row.iter().position(|c| *c).unwrap();
    let right = 63 - row.iter().rposition(|c| *c).unwrap();
    assert_eq!(left, right);
    // the cube's front face at x = 3.5, half-width 0.5, 90° FOV: 0.5/3.5 of the half-width
    let expect = 64.0 * (1.0 - 0.5 / 3.5) / 2.0;
    assert!((left as f32 - expect).abs() <= 1.0, "{left} vs {expect}");
}

#[test]
fn nearer_things_hide_farther_ones_in_any_order() {
    let near = Mat4::translation(Vec3::new(3.0, 0.0, 0.0));
    let far = Mat4::trs(Vec3::new(6.0, 0.0, 0.0), Quat::IDENTITY, Vec3::splat(3.0));
    for order in [true, false] {
        let mut s = Scene3D::new(cam());
        let c = prims::cube();
        if order {
            s.add(&c, unlit(Color::RED), near)
                .add(&c, unlit(Color::BLUE), far);
        } else {
            s.add(&c, unlit(Color::BLUE), far)
                .add(&c, unlit(Color::RED), near);
        }
        let px = render(&s, 32, 32);
        assert_eq!(
            px[16 * 32 + 16],
            termarc_light::linear(Color::RED),
            "order {order}"
        );
    }
}

#[test]
fn shared_edges_cover_every_pixel_exactly_once() {
    // a plane split into two triangles, viewed straight on, filling the view: with additive
    // counting there must be no gaps and no double coverage along the diagonal
    let size = 40u32;
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(0.0, 0.0, 10.0),
        pitch: -FRAC_PI_2,
        fov_y: 0.3,
        ..Default::default()
    });
    s.add(
        &prims::plane(40.0, 1.0),
        unlit(Color::WHITE),
        Mat4::IDENTITY,
    );
    let mut t = Target::default();
    render_into(&s, size, size, &mut t);
    assert!(t.depth.iter().all(|d| *d < 1.0), "no gaps");
    // shift by fractions of a pixel: still no gaps (and the diagonal never doubles: depth
    // writes are equal, which we can't see; so check a sliver triangle pair below instead)
    for k in 0..8 {
        let mut s2 = s.clone();
        s2.instances[0].transform =
            Mat4::translation(Vec3::new(0.013 * k as f32, 0.007 * k as f32, 0.0));
        render_into(&s2, size, size, &mut t);
        assert!(t.depth.iter().all(|d| *d < 1.0), "shift {k}: no gaps");
    }
}

#[test]
fn the_top_left_rule_splits_a_shared_edge() {
    // two triangles sharing a vertical edge exactly through pixel centres (x = 8.5 in a 16-px
    // view): each pixel column on the edge belongs to exactly one triangle
    let h = 1.0f32;
    let quad = |x0: f32, x1: f32| {
        // in view space x0..x1 on y (screen x), facing the camera at distance 1
        vec![
            Vertex {
                pos: Vec3::new(1.0, -x0, -h),
                normal: -Vec3::X,
                uv: [0.0, 0.0],
            },
            Vertex {
                pos: Vec3::new(1.0, -x1, -h),
                normal: -Vec3::X,
                uv: [0.0, 0.0],
            },
            Vertex {
                pos: Vec3::new(1.0, -x1, h),
                normal: -Vec3::X,
                uv: [0.0, 0.0],
            },
            Vertex {
                pos: Vec3::new(1.0, -x0, h),
                normal: -Vec3::X,
                uv: [0.0, 0.0],
            },
        ]
    };
    // 90° FOV, 16 px: x pixel centre 8.5 is screen x = (8.5/16)*2-1 = 0.0625 → view y = -0.0625
    let e = 0.0625;
    let left = Mesh::new(quad(-1.0, e), vec![0, 1, 2, 0, 2, 3]);
    let right = Mesh::new(quad(e, 1.0), vec![0, 1, 2, 0, 2, 3]);
    let mut a = Scene3D::new(cam());
    a.add(&left, unlit(Color::RED), Mat4::IDENTITY);
    let mut b = Scene3D::new(cam());
    b.add(&right, unlit(Color::BLUE), Mat4::IDENTITY);
    let (pa, pb) = (render(&a, 16, 16), render(&b, 16, 16));
    for y in 2..14 {
        let i = y * 16 + 8;
        assert!(
            is_sky(&a, pa[i]) != is_sky(&b, pb[i]),
            "row {y}: the edge pixel is drawn by exactly one side"
        );
    }
}

#[test]
fn back_faces_are_culled_and_near_clipping_is_clean() {
    // inside a cube: all faces point away, nothing is drawn
    let mut s = Scene3D::new(cam());
    s.add(&prims::cube(), unlit(Color::RED), Mat4::IDENTITY);
    assert!(render(&s, 16, 16).iter().all(|p| is_sky(&s, *p)));
    // a floor running from behind the camera to far ahead: clipped at the near plane, it
    // still fills the lower half of the view without spikes
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(0.0, 0.0, 1.0),
        ..cam()
    });
    s.add(
        &prims::plane(200.0, 1.0),
        unlit(Color::GREEN),
        Mat4::IDENTITY,
    );
    let px = render(&s, 32, 32);
    for x in 0..32 {
        assert!(!is_sky(&s, px[31 * 32 + x]), "bottom row covered at {x}");
        assert!(is_sky(&s, px[x]), "top row is sky at {x}");
    }
}

#[test]
fn perspective_correct_textures() {
    // a checker floor: texel boundaries are straight lines converging to the horizon, so a
    // column of pixels down the centre sees each checker row in order, never out of order
    let tex = MeshTexture::from_fn(2, 2, |x, y| {
        if (x + y) % 2 == 0 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        }
    });
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(0.0, 0.0, 1.0),
        pitch: -0.4,
        ..cam()
    });
    let mut m = Material::textured(tex);
    m.unlit = true;
    s.add(&prims::plane(400.0, 200.0), m, Mat4::IDENTITY);
    let px = render(&s, 64, 64);
    // walking up the centre column, distance grows, so checker changes become more frequent
    let mut runs = Vec::new();
    let mut last = px[63 * 64 + 31][0] > 0.5;
    let mut len = 0;
    for y in (20..64).rev() {
        let v = px[y * 64 + 31][0] > 0.5;
        if v == last {
            len += 1;
        } else {
            runs.push(len);
            len = 1;
            last = v;
        }
    }
    assert!(runs.len() >= 4, "{runs:?}");
    assert!(
        runs.windows(2).all(|w| w[1] <= w[0] + 1),
        "runs shrink with distance: {runs:?}"
    );
}

#[test]
fn lighting_follows_the_sun_and_fog_follows_distance() {
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(0.0, 0.0, 6.0),
        pitch: -FRAC_PI_2,
        fov_y: 0.6,
        ..Default::default()
    });
    s.ambient = Color::BLACK;
    s.sun.dir = Vec3::new(0.0, 0.0, -1.0);
    s.add(
        &prims::plane(10.0, 1.0),
        Material::color(Color::WHITE),
        Mat4::IDENTITY,
    );
    let lit = render(&s, 8, 8)[36];
    s.sun.dir = Vec3::new(1.0, 0.0, -1.0).normalize();
    let slanted = render(&s, 8, 8)[36];
    assert!(
        // Lambert, plus a little GGX specular from the default dielectric
        (slanted[0] / (lit[0] * std::f32::consts::FRAC_1_SQRT_2) - 1.0).abs() < 0.01,
        "Lambert: {lit:?} {slanted:?}"
    );
    s.fog = termarc_mesh::Fog3 {
        color: Color::RED,
        density: 0.5,
        ..Default::default()
    };
    let fogged = render(&s, 8, 8)[36];
    assert!(
        fogged[0] > slanted[0] && fogged[1] < slanted[1],
        "fog tints toward red"
    );
}

#[test]
fn transparent_texels_are_cut_out() {
    let tex = MeshTexture::from_fn(2, 1, |x, _| {
        if x == 0 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 0, 0]
        }
    });
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(0.0, 0.0, 4.0),
        pitch: -FRAC_PI_2,
        fov_y: 0.5,
        ..Default::default()
    });
    let mut m = Material::textured(tex);
    m.unlit = true;
    s.add(&prims::plane(2.0, 1.0), m, Mat4::IDENTITY);
    let px = render(&s, 32, 32);
    let covered = px.iter().filter(|p| !is_sky(&s, **p)).count();
    let full = {
        let mut s2 = s.clone();
        s2.instances[0].material = unlit(Color::RED);
        render(&s2, 32, 32)
            .iter()
            .filter(|p| !is_sky(&s2, **p))
            .count()
    };
    assert!(
        (covered as f32 / full as f32 - 0.5).abs() < 0.08,
        "{covered} of {full}"
    );
}

#[test]
fn threading_never_changes_a_pixel() {
    // one thread against many (setup split by instances, drawing by row bands)
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(-6.0, -4.0, 3.0),
        yaw: 0.5,
        pitch: -0.3,
        ..cam()
    });
    let c = prims::sphere(0.5, 16, 8);
    for i in 0..200 {
        let p = Vec3::new((i % 20) as f32 * 1.1, (i / 20) as f32 * 1.1, 0.5);
        s.add(
            &c,
            Material::color(Color::rgb((i * 7 % 255) as u8, 120, 200)),
            Mat4::translation(p),
        );
    }
    let mut a = Target::default();
    let mut b = Target::default();
    termarc_mesh::raster::render_threads(&s, 320, 200, &mut a, 1);
    termarc_mesh::raster::render_threads(&s, 320, 200, &mut b, 16);
    assert_eq!(a.color, b.color);
    assert_eq!(a.depth, b.depth);
    assert!(a.depth.iter().any(|d| *d < 1.0));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn random_scenes_never_panic_or_produce_garbage(
        px in -20f32..20.0, py in -20f32..20.0, pz in -5f32..10.0,
        yaw in -4f32..4.0, pitch in -1.5f32..1.5, fov in 0.1f32..2.5,
        objs in proptest::collection::vec((-15f32..15.0, -15f32..15.0, -3f32..3.0, 0.05f32..6.0, -3f32..3.0), 0..30),
        w in 1u32..48, h in 1u32..48,
    ) {
        let mut s = Scene3D::new(Camera3 { pos: Vec3::new(px, py, pz), yaw, pitch, fov_y: fov, ..Default::default() });
        let c = prims::cube();
        for (x, y, z, sc, r) in objs {
            s.add(&c, Material::color(Color::rgb(200, 100, 50)), Mat4::trs(Vec3::new(x, y, z), Quat::from_axis_angle(Vec3::new(0.2, 0.4, 1.0), r), Vec3::splat(sc)));
        }
        let mut t = Target::default();
        render_into(&s, w, h, &mut t);
        prop_assert_eq!(t.color.len(), (w * h) as usize);
        prop_assert!(t.color.iter().all(|p| p.iter().all(|v| v.is_finite() && *v >= 0.0)));
        prop_assert!(t.depth.iter().all(|d| (0.0..=1.0).contains(d)));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Frustum culling only ever drops instances that draw nothing: rendering each random
    /// instance alone, culled or not, the culled ones leave every pixel as sky.
    #[test]
    fn culling_never_drops_a_visible_instance(
        yaw in -3.1f32..3.1, pitch in -1.2f32..1.2, fov in 0.3f32..2.0,
        x in -30f32..30.0, y in -30f32..30.0, z in -10f32..10.0, sc in 0.1f32..8.0,
    ) {
        let cam = Camera3 { pos: Vec3::ZERO, yaw, pitch, fov_y: fov, far: 40.0, ..Default::default() };
        let mut s = Scene3D::new(cam);
        s.add(&prims::sphere(0.5, 8, 4), unlit(Color::RED), Mat4::trs(Vec3::new(x, y, z), Quat::IDENTITY, Vec3::splat(sc)));
        let f = termarc_mesh::Frustum::of(&cam.view_projection(1.5));
        if !f.instance_visible(&s.instances[0]) {
            let px = render(&s, 30, 20);
            prop_assert!(px.iter().all(|p| is_sky(&s, *p)), "culled but visible");
        }
    }
}
