//! Materials, lights, shadows, environments, fog and post-processing (phase R2), on the
//! CPU renderer. The GPU pass is compared against this renderer in termarc-gpu.
#![allow(missing_docs)]

use std::f32::consts::FRAC_PI_2;

use proptest::prelude::*;
use termarc_mesh::env::{dir_to_uv, uv_to_dir};
use termarc_mesh::raster::render;
use termarc_mesh::{
    Camera3, Color, Environment, Fog3, Mat4, Material, MeshTexture, PointLight, Post, Quality,
    Scene3D, Shadows, Vec3, hdr, post, prims, shadow,
};

fn top_down(height: f32) -> Camera3 {
    Camera3 {
        pos: Vec3::new(0.0, 0.0, height),
        pitch: -FRAC_PI_2,
        fov_y: 0.8,
        ..Default::default()
    }
}

fn floor_scene() -> Scene3D {
    let mut s = Scene3D::new(top_down(6.0));
    s.ambient = Color::BLACK;
    s.sun.dir = Vec3::new(0.0, 0.0, -1.0);
    s.add(
        &prims::plane(40.0, 1.0),
        Material::color(Color::WHITE),
        Mat4::IDENTITY,
    );
    s
}

fn luma(p: [f32; 3]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

#[test]
fn mip_chains_average_in_linear_light_down_to_one_texel() {
    // black and white: the average is half the light, which sRGB encodes as 188
    let t = MeshTexture::from_fn(4, 2, |x, _| {
        if x % 2 == 0 {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    assert_eq!(t.levels(), 3);
    assert_eq!(
        t.mips.iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(),
        [(4, 2), (2, 1), (1, 1)]
    );
    assert_eq!(t.mips[2].2[0], 188);
    // linear data averages its values
    let n = MeshTexture::from_fn_linear(2, 2, |x, _| {
        if x == 0 {
            [0, 0, 0, 255]
        } else {
            [254, 254, 254, 255]
        }
    });
    assert_eq!(n.mips[1].2[0], 127);
}

#[test]
fn trilinear_samples_hit_texels_exactly_at_their_centres() {
    let t = MeshTexture::from_fn(4, 4, |x, y| [(x * 60) as u8, (y * 60) as u8, 0, 255]);
    for (x, y) in [(0u32, 0u32), (3, 1), (2, 3)] {
        let uv = [(x as f32 + 0.5) / 4.0, (y as f32 + 0.5) / 4.0];
        let (a, b) = (t.sample(uv, 0.0), t.texel(0, x as i32, y as i32));
        assert!((0..4).all(|c| (a[c] - b[c]).abs() < 1e-6), "{a:?} {b:?}");
    }
    // repeat wrapping: a whole tile over is the same sample
    let (a, b) = (t.sample([0.3, 0.7], 0.4), t.sample([1.3, -0.3], 0.4));
    assert!((0..4).all(|c| (a[c] - b[c]).abs() < 1e-5), "{a:?} {b:?}");
    // past the chain's end, the last level
    assert_eq!(t.sample([0.3, 0.7], 99.0), t.sample([0.1, 0.1], 2.0));
}

#[test]
fn distant_surfaces_use_blurrier_mips() {
    let s = floor_scene();
    let sh = termarc_mesh::Shading::of(&s, 64, 64);
    let near = sh.texture_lod(1.0, 1024.0, 2.0, 1.0);
    let far = sh.texture_lod(1.0, 1024.0, 16.0, 1.0);
    let grazing = sh.texture_lod(1.0, 1024.0, 2.0, 0.3);
    assert!(
        (far - near - 3.0).abs() < 1e-4,
        "8× farther is 3 levels: {near} {far}"
    );
    assert!(grazing > near);
}

#[test]
fn tangents_follow_the_uvs_with_gltf_handedness() {
    let p = prims::plane(2.0, 1.0);
    for t in &p.tangents {
        assert!((t.xyz() - Vec3::X).length() < 1e-5, "{t:?}");
        // the bitangent (n × t · w) is image-up: +y on this plane, whose v runs toward −y
        assert_eq!(t.w, 1.0);
    }
    assert!(
        p.density.iter().all(|d| (d - 0.5).abs() < 1e-5),
        "1 uv over 2 m"
    );
}

#[test]
fn a_normal_map_tilts_the_shading() {
    let tilted = |r: u8| {
        let mut s = floor_scene();
        s.sun.dir = Vec3::new(-1.0, 0.0, -1.0).normalize(); // light from +x
        let n = MeshTexture::from_fn_linear(2, 2, move |_, _| [r, 128, 230, 255]);
        let mut m = Material::color(Color::WHITE);
        m.normal_map = Some(n);
        s.instances[0].material = m;
        luma(render(&s, 8, 8)[36])
    };
    let flat = {
        let s = {
            let mut s = floor_scene();
            s.sun.dir = Vec3::new(-1.0, 0.0, -1.0).normalize();
            s
        };
        luma(render(&s, 8, 8)[36])
    };
    assert!(
        tilted(200) > flat * 1.1,
        "toward the light: {} vs {flat}",
        tilted(200)
    );
    assert!(tilted(56) < flat * 0.9, "away from it");
}

#[test]
fn metals_tint_their_reflections_and_rough_ones_blur_them() {
    let mut s = Scene3D::new(top_down(4.0));
    s.environment = Some(Environment::gradient(
        [1.0, 1.0, 1.0],
        [0.2, 0.2, 0.2],
        [0.0, 0.0, 0.0],
    ));
    s.sun.intensity = 0.0;
    let mut gold = Material::color(Color::rgb(255, 180, 60));
    gold.metallic = 1.0;
    gold.roughness = 0.1;
    // a floor facing up reflects the zenith
    s.add(&prims::plane(40.0, 1.0), gold, Mat4::IDENTITY);
    let p = render(&s, 8, 8)[36];
    assert!(p[0] > p[2] * 2.0, "gold reflection: {p:?}");
    s.instances[0].material.metallic = 0.0;
    s.instances[0].material.color = Color::rgb(20, 20, 20);
    let dark = render(&s, 8, 8)[36];
    assert!(luma(dark) < luma(p), "a dark dielectric reflects little");
}

#[test]
fn a_constant_environment_lights_evenly_from_every_side() {
    let env = Environment::from_equirect(64, 32, vec![[0.5, 0.25, 0.125]; 64 * 32], 64);
    for d in [
        Vec3::Z,
        -Vec3::Z,
        Vec3::X,
        Vec3::new(0.3, -0.6, 0.2).normalize(),
    ] {
        let irr = env.irradiance(d);
        for c in 0..3 {
            let want = [0.5, 0.25, 0.125][c];
            assert!((irr[c] / want - 1.0).abs() < 0.02, "{d:?}: {irr:?}");
        }
        assert_eq!(env.sample(d, 1.5), [0.5, 0.25, 0.125]);
    }
}

#[test]
fn a_bright_sky_lights_tops_more_than_bottoms() {
    let env = Environment::gradient([2.0, 2.0, 2.0], [0.5, 0.5, 0.5], [0.0, 0.0, 0.0]);
    assert!(luma(env.irradiance(Vec3::Z)) > 3.0 * luma(env.irradiance(-Vec3::Z)));
}

proptest! {
    #[test]
    fn panorama_coordinates_round_trip(u in 0.001f32..0.999, v in 0.01f32..0.99) {
        let (u2, v2) = dir_to_uv(uv_to_dir(u, v));
        prop_assert!((u2 - u).abs() < 1e-3 && (v2 - v).abs() < 1e-3, "{u} {v} → {u2} {v2}");
    }

    /// The decoder never panics, whatever the bytes.
    #[test]
    fn hdr_decoding_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
        let mut b = b"#?RADIANCE\n\n-Y 2 +X 9\n".to_vec();
        b.extend(bytes);
        let _ = hdr::decode(&b);
    }
}

#[test]
fn hdr_files_round_trip_and_rle_scanlines_decode() {
    let px: Vec<[f32; 3]> = (0..12)
        .map(|i| [i as f32 * 0.5, 100.0 / (i as f32 + 1.0), 0.0])
        .collect();
    let img = hdr::decode(&hdr::encode(4, 3, &px)).unwrap();
    assert_eq!((img.width, img.height), (4, 3));
    for (a, b) in img.pixels.iter().zip(&px) {
        for c in 0..3 {
            assert!(
                (a[c] - b[c]).abs() <= b[c].abs() / 128.0 + 1e-6,
                "{a:?} {b:?}"
            );
        }
    }
    // one RLE scanline, 8 wide: R a run of 8×128, G literals, B a run, E a run of 129
    let mut f = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 8\n".to_vec();
    f.extend([2, 2, 0, 8]);
    f.extend([128 + 8, 128]);
    f.extend([8, 0, 16, 32, 48, 64, 80, 96, 112]);
    f.extend([128 + 8, 0]);
    f.extend([128 + 8, 129]);
    let img = hdr::decode(&f).unwrap();
    assert_eq!(img.pixels[0], [1.0, 0.0, 0.0]);
    assert_eq!(img.pixels[3], [1.0, 0.375, 0.0]);
    assert!(hdr::decode(b"P6 not hdr").is_err());
}

#[test]
fn objects_cast_sun_shadows_and_the_shadow_is_sharp_edged() {
    let mut s = floor_scene();
    s.camera = Camera3 {
        pos: Vec3::new(0.0, 0.0, 12.0),
        pitch: -FRAC_PI_2,
        fov_y: 0.9,
        ..Default::default()
    };
    s.shadows = Shadows {
        enabled: true,
        cascades: 3,
        distance: 30.0,
        resolution: 512,
    };
    // a 4 × 4 m roof (half-extents 2) above the floor (it hides nothing from the camera: it's off to +y)
    s.add(
        &prims::cuboid(Vec3::new(2.0, 2.0, 0.2)),
        Material::color(Color::WHITE),
        Mat4::translation(Vec3::new(0.0, 3.0, 3.0)),
    );
    let sh = termarc_mesh::Shading::of(&s, 64, 64);
    let under = sh.sun_visibility(Vec3::new(0.0, 3.0, 0.0), Vec3::Z);
    let open = sh.sun_visibility(Vec3::new(0.0, -3.0, 0.0), Vec3::Z);
    let roof_top = sh.sun_visibility(Vec3::new(0.0, 3.0, 3.1), Vec3::Z);
    assert_eq!(under, 0.0);
    assert_eq!(open, 1.0);
    assert_eq!(roof_top, 1.0, "no self-shadowing acne");
    // the PCF edge: partly lit across a few texels at the roof's shadow boundary
    let edge = sh.sun_visibility(Vec3::new(2.0, 3.0, 0.0), Vec3::Z);
    let inside = sh.sun_visibility(Vec3::new(1.8, 3.0, 0.0), Vec3::Z);
    let outside = sh.sun_visibility(Vec3::new(2.2, 3.0, 0.0), Vec3::Z);
    assert!(
        inside <= edge && edge <= outside && inside < outside,
        "{inside} {edge} {outside}"
    );
}

#[test]
fn cascades_cover_the_shadow_distance_and_do_not_swim() {
    let mut s = floor_scene();
    s.camera = Camera3 {
        pos: Vec3::new(0.0, 0.0, 2.0),
        pitch: -0.3,
        ..Default::default()
    };
    s.shadows = Shadows {
        enabled: true,
        cascades: 3,
        distance: 50.0,
        resolution: 1024,
    };
    let cs = shadow::cascades(&s, 1.6);
    assert_eq!(cs.len(), 3);
    assert!(cs[0].split < cs[1].split && cs[1].split < cs[2].split);
    assert!((cs[2].split - 50.0).abs() < 1e-3);
    assert!(cs[0].texel < cs[2].texel, "near cascades are sharper");
    // a small camera move keeps a fixed world point on the same shadow texel grid
    let p = Vec3::new(3.0, 1.0, 0.0);
    let frac = |cs: &[shadow::Cascade]| {
        let q = cs[0].view_proj * p.extend(1.0);
        let u = (q.x * 0.5 + 0.5) * 1024.0;
        u - u.floor()
    };
    let a = frac(&cs);
    s.camera.pos.x += 0.013;
    let b = frac(&shadow::cascades(&s, 1.6));
    assert!((a - b).abs() < 1e-2, "texel-snapped: {a} vs {b}");
}

#[test]
fn point_lights_fall_off_and_stop_at_their_radius() {
    let mut s = floor_scene();
    s.sun.intensity = 0.0;
    s.lights.push(PointLight {
        pos: Vec3::new(0.0, 0.0, 1.0),
        color: Color::rgb(255, 128, 0),
        intensity: 3.0,
        radius: 4.0,
    });
    let sh = termarc_mesh::Shading::of(&s, 32, 32);
    let surf = termarc_mesh::shade::Surface {
        albedo: [1.0; 3],
        normal: Vec3::Z,
        geo_normal: Vec3::Z,
        roughness: 1.0,
        metallic: 0.0,
        ao: 1.0,
        emissive: [0.0; 3],
    };
    let at = |x: f32| sh.light(&surf, Vec3::new(x, 0.0, 0.0), 1.0);
    let (a, b, c) = (at(0.0), at(2.0), at(3.8)); // 3.8 m along is 3.93 m from the lamp
    assert!(
        a[0] > b[0] && b[0] > c[0] && c[0] > 0.0,
        "{a:?} {b:?} {c:?} lamps {:?}",
        sh.lamps
    );
    assert!(a[0] > a[1] * 1.5, "orange");
    assert_eq!(at(4.5), [0.0; 3], "beyond the radius");
}

#[test]
fn emissive_surfaces_glow_in_the_dark() {
    let mut s = floor_scene();
    s.sun.intensity = 0.0;
    s.instances[0].material.emissive = Color::rgb(255, 0, 0);
    s.instances[0].material.emissive_strength = 0.5;
    let p = render(&s, 8, 8)[36];
    assert!((p[0] - 0.5).abs() < 1e-5 && p[1] == 0.0, "{p:?}");
}

#[test]
fn height_fog_is_thicker_low_down_and_light_shafts_add_light() {
    let mut s = floor_scene();
    s.fog = Fog3 {
        color: Color::rgb(128, 128, 128),
        density: 0.2,
        falloff: 0.8,
        height: 0.0,
        shafts: 0.0,
    };
    // the same 10 m of view, near the ground and high up
    let mut a = s.clone();
    a.camera.pos = Vec3::new(0.0, 0.0, 0.5);
    let mut b = s.clone();
    b.camera.pos = Vec3::new(0.0, 0.0, 5.0);
    let la = termarc_mesh::Shading::of(&a, 8, 8).fog_depth(Vec3::new(10.0, 0.0, 0.5));
    let lb = termarc_mesh::Shading::of(&b, 8, 8).fog_depth(Vec3::new(10.0, 0.0, 5.0));
    assert!(la > 30.0 * lb, "{la} {lb}");
    // the exact integral: uniform fog (no falloff) is density × distance
    let mut u = s.clone();
    u.fog.falloff = 0.0;
    let d = termarc_mesh::Shading::of(&u, 8, 8).fog_depth(Vec3::new(3.0, 4.0, 6.0));
    assert!((d - 0.2 * 5.0).abs() < 1e-5, "{d}");
    // shafts: sunlit fog brightens the view (shadows enabled so the march has maps)
    s.shadows.enabled = true;
    s.camera = Camera3 {
        pos: Vec3::new(0.0, 0.0, 1.0),
        ..Default::default()
    };
    s.sun.dir = Vec3::new(1.0, 0.0, -0.3).normalize();
    // a pixel low in the view, on the floor (fog applies to geometry, not the backdrop)
    let px = 14 * 16 + 8;
    let dim = luma(render(&s, 16, 16)[px]);
    s.fog.shafts = 2.0;
    let bright = luma(render(&s, 16, 16)[px]);
    assert!(bright > dim, "{bright} > {dim}");
    s.quality = Quality::Simple;
    assert_eq!(
        luma(render(&s, 16, 16)[px]),
        dim,
        "no shafts in simple quality"
    );
}

#[test]
fn default_post_processing_changes_nothing_but_clamping() {
    assert!(post::is_identity(&Post::default()));
    for c in [[0.2, 0.5, 0.9], [1.5, -0.1, 0.0]] {
        let want = c.map(|v: f32| v.clamp(0.0, 1.0));
        assert_eq!(post::finish(c, [0.0; 3], &Post::default(), [1.0; 3]), want);
    }
}

#[test]
fn tone_mapping_is_monotonic_and_bloom_spreads_bright_light() {
    let mut last = -1.0;
    for i in 0..200 {
        let v = post::aces(i as f32 * 0.1);
        assert!(v >= last && (0.0..=1.0).contains(&v));
        last = v;
    }
    // one very bright pixel in a dark image glows into its neighbours
    let (w, h) = (32u32, 32u32);
    let mut img = vec![[0.0f32; 3]; (w * h) as usize];
    img[(16 * w + 16) as usize] = [400.0, 400.0, 400.0];
    let p = Post {
        bloom: 1.0,
        ..Default::default()
    };
    let levels = post::bloom_chain(&img, w, h, &p);
    assert_eq!(levels.len(), 4, "32 → 16, 8, 4, 2");
    let near = post::bloom_at(&levels, 18, 16, w, h)[0];
    let far = post::bloom_at(&levels, 2, 2, w, h)[0];
    assert!(near > 0.1 && far < near * 0.1, "{near} {far}");
}

#[test]
fn simple_quality_is_close_to_full_without_the_expensive_parts() {
    let mut s = floor_scene();
    s.environment = Some(Environment::gradient(
        [0.4, 0.4, 0.5],
        [0.2, 0.2, 0.2],
        [0.05, 0.05, 0.05],
    ));
    s.add(
        &prims::sphere(1.0, 16, 8),
        Material::color(Color::rgb(200, 100, 50)),
        Mat4::translation(Vec3::new(0.0, 0.0, 1.0)),
    );
    let full = render(&s, 32, 32);
    s.quality = Quality::Simple;
    let simple = render(&s, 32, 32);
    let diff: f32 = full
        .iter()
        .zip(&simple)
        .map(|(a, b)| (luma(*a) - luma(*b)).abs())
        .sum::<f32>()
        / full.len() as f32;
    assert!(diff > 0.0 && diff < 0.1, "{diff}");
}
