//! The caster: projection, surfaces, sprites, doors and shadows.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::Color;
use termarc_raycast::*;

const FOV: f32 = 1.4;

/// A world from rows: '#' solid, '.' floor 0 / ceiling 2, digits raise the floor by d/4,
/// 'D' a shut door, 'd' a half-open door.
fn world(rows: &[&str]) -> GridWorld {
    let w = GridWorld::new(rows[0].len() as u32, rows.len() as u32, Cell::solid(1));
    w.edit(|set| {
        for (y, r) in rows.iter().enumerate() {
            for (x, ch) in r.chars().enumerate() {
                let c = match ch {
                    '#' => Cell::solid(1),
                    '.' => Cell::open(0.0, 2.0, 1, 2, 3),
                    'D' => Cell {
                        closed: 1.0,
                        ..Cell::open(0.0, 2.0, 4, 2, 3)
                    },
                    'd' => Cell {
                        closed: 0.5,
                        ..Cell::open(0.0, 2.0, 4, 2, 3)
                    },
                    c if c.is_ascii_digit() => {
                        Cell::open(c.to_digit(10).unwrap() as f32 / 4.0, 2.0, 5, 2, 3)
                    }
                    _ => panic!("bad map char {ch}"),
                };
                set(x as u32, y as u32, c);
            }
        }
    });
    w
}

fn cam(x: f32, y: f32, yaw: f32) -> ViewCamera {
    ViewCamera {
        pos: Vec3::new(x, y, 1.0),
        yaw,
        pitch: 0.0,
        fov: FOV,
    }
}

/// Rows (of `h`) in screen column `sx` that see a wall.
fn wall_rows(w: &GridWorld, c: &ViewCamera, sx: f32, h: u32) -> u32 {
    w.read(|d| {
        (0..h)
            .filter(|&y| {
                let sy = 1.0 - 2.0 * (y as f32 + 0.5) / h as f32;
                cast(d, c.pos, c.ray(sx, sy, 1.0), 100.0)
                    .is_some_and(|h| h.surface == Surface::Wall)
            })
            .count() as u32
    })
}

/// A 14×40 room (open x 1..13, y 1..39): the east wall at x = 13 spans the whole view.
fn room() -> GridWorld {
    let mut rows = vec!["#".repeat(14)];
    for _ in 0..38 {
        rows.push(format!("#{}#", ".".repeat(12)));
    }
    rows.push("#".repeat(14));
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    world(&refs)
}

#[test]
fn wall_height_is_inverse_to_distance() {
    let w = room();
    // the east wall is at x = 13
    let near = wall_rows(&w, &cam(11.0, 20.0, 0.0), 0.0, 2000);
    let far = wall_rows(&w, &cam(9.0, 20.0, 0.0), 0.0, 2000);
    // 2 units high at distance 2 vs 4: projected heights 2/2 vs 2/4 of the half-view
    let ratio = near as f32 / far as f32;
    assert!((ratio - 2.0).abs() < 0.02, "{near} vs {far}");
    let k = (FOV / 2.0).tan();
    let want = (2.0 / 4.0) / k * 1000.0; // rows per unit tan at h = 2000
    assert!((far as f32 - want).abs() <= 2.0, "{far} vs {want}");
}

#[test]
fn a_flat_wall_has_the_same_height_across_the_view() {
    let w = room();
    let c = cam(6.0, 20.0, 0.0);
    let heights: Vec<u32> = (-8..=8)
        .map(|i| wall_rows(&w, &c, i as f32 / 10.0, 600))
        .collect();
    let (lo, hi) = (heights.iter().min().unwrap(), heights.iter().max().unwrap());
    assert!(hi - lo <= 1, "fish-eye: {heights:?}");
}

#[test]
fn wall_u_runs_continuously_across_cells() {
    let w = room();
    let c = cam(6.0, 20.0, 0.0);
    w.read(|d| {
        let mut prev: Option<(f32, f32)> = None;
        for i in 0..400 {
            let sx = -0.6 + i as f32 * 0.003;
            let h = cast(d, c.pos, c.ray(sx, 0.0, 1.0), 100.0).unwrap();
            assert_eq!(h.surface, Surface::Wall);
            if let Some((py, pu)) = prev {
                // u follows world y on this face, wrapping at cell seams
                let du = h.uv.0 - pu;
                let dy = h.pos.y - py;
                let wrapped = (du - dy).abs() > 0.5;
                assert!(
                    (du - dy).abs() < 1e-3 || (wrapped && (du.abs() - 1.0).abs() < 0.05),
                    "u jump {du} for dy {dy}"
                );
            }
            prev = Some((h.pos.y, h.uv.0));
        }
    });
}

#[test]
fn sprites_hide_behind_walls_and_in_front_of_them() {
    let w = world(&[
        "##########",
        "#........#",
        "#....#...#",
        "#........#",
        "##########",
    ]);
    let tex = TextureSet::new(vec![Texture::solid([200, 0, 0, 255]); 6]);
    let mut v = GridView::new(w.clone(), tex.clone(), cam(1.5, 2.5, 0.0));
    v.sprites.push(Sprite {
        pos: Vec3::new(7.5, 2.5, 0.0),
        width: 0.8,
        height: 1.5,
        tex: 0,
        tint: Color::WHITE,
        bright: true,
    });
    let d = v.camera.ray(0.0, 0.0, 1.0);
    let t_wall = w.read(|wd| cast(wd, v.camera.pos, d, 100.0).unwrap().t);
    tex.read(|t| {
        assert!(
            sprite_hit(&v, t, v.camera.pos, d, t_wall).is_none(),
            "behind the pillar"
        );
        assert!(
            sprite_hit(&v, t, v.camera.pos, d, 100.0).is_some(),
            "without it, seen"
        );
    });
    v.sprites[0].pos = Vec3::new(3.5, 2.5, 0.0);
    tex.read(|t| {
        assert!(
            sprite_hit(&v, t, v.camera.pos, d, t_wall).is_some(),
            "in front"
        )
    });
}

#[test]
fn a_step_shows_its_riser_and_its_top() {
    let w = world(&[
        "############",
        "#..........#",
        "#.....2222.#",
        "#..........#",
        "############",
    ]);
    let c = ViewCamera {
        pos: Vec3::new(2.5, 2.5, 1.0),
        yaw: 0.0,
        pitch: -0.25,
        fov: FOV,
    };
    let seq: Vec<(Surface, u8)> = w.read(|d| {
        let mut seq = Vec::new();
        for y in 0..400 {
            let sy = 1.0 - 2.0 * (y as f32 + 0.5) / 400.0;
            let h = cast(d, c.pos, c.ray(0.0, sy, 1.0), 100.0).unwrap();
            let key = (h.surface, h.tex);
            if seq.last() != Some(&key) {
                seq.push(key);
            }
        }
        seq
    });
    // top to bottom: ceiling, far wall, the step's top (raised floor), its riser, the floor
    assert_eq!(
        seq,
        vec![
            (Surface::Ceiling, 3),
            (Surface::Wall, 1),
            (Surface::Floor, 2),
            (Surface::Wall, 5),
            (Surface::Floor, 2)
        ]
    );
    // and the step's top is at its height
    w.read(|d| {
        let h = cast(d, c.pos, c.ray(0.0, -0.12, 1.0), 100.0).unwrap();
        if h.surface == Surface::Floor && h.cell.0 >= 6 {
            assert!((h.pos.z - 0.5).abs() < 1e-4);
        }
    });
}

#[test]
fn doors_block_until_open() {
    let w = world(&["#####", "#.D.#", "#####"]);
    w.read(|d| {
        let h = cast(d, Vec3::new(1.5, 1.5, 1.0), Vec3::new(1.0, 0.0, 0.0), 10.0).unwrap();
        assert_eq!((h.surface, h.tex, h.cell), (Surface::Wall, 4, (2, 1)));
        assert!(blocked(
            d,
            Vec3::new(1.5, 1.5, 0.5),
            Vec3::new(3.5, 1.5, 0.5)
        ));
    });
    let w = world(&["#####", "#.d.#", "#####"]);
    w.read(|d| {
        // half open: the gap is at the bottom (0..1); above it, the door
        assert!(!blocked(
            d,
            Vec3::new(1.5, 1.5, 0.5),
            Vec3::new(3.5, 1.5, 0.5)
        ));
        assert!(blocked(
            d,
            Vec3::new(1.5, 1.5, 1.5),
            Vec3::new(3.5, 1.5, 1.5)
        ));
        let h = cast(d, Vec3::new(1.5, 1.5, 1.5), Vec3::new(1.0, 0.0, 0.0), 10.0).unwrap();
        assert_eq!(
            (h.surface, h.cell),
            (Surface::Wall, (2, 1)),
            "the door's face"
        );
        let up = Vec3::new(1.0, 0.0, 0.6).normalize();
        let h = cast(d, Vec3::new(1.5, 1.5, 0.3), up, 10.0).unwrap();
        assert_eq!(
            (h.surface, h.tex),
            (Surface::Ceiling, 4),
            "the door's underside"
        );
    });
}

#[test]
fn pitch_moves_the_horizon() {
    let level = ViewCamera {
        pos: Vec3::new(0.0, 0.0, 1.0),
        yaw: 0.3,
        pitch: 0.0,
        fov: FOV,
    };
    assert!(level.ray(0.0, 0.0, 1.6).z.abs() < 1e-6);
    let up = ViewCamera {
        pitch: 0.3,
        ..level
    };
    assert!((up.ray(0.0, 0.0, 1.6).z - 0.3f32.sin()).abs() < 1e-5);
    // the horizon (z = 0) moves down the screen by tan(pitch)/tan(fov/2)·aspect
    let sy = -(0.3f32).tan() / (FOV / 2.0).tan() * 1.6;
    assert!(up.ray(0.0, sy, 1.6).z.abs() < 1e-5);
}

#[test]
fn lights_shade_and_walls_shadow() {
    let w = world(&[
        "##########",
        "#........#",
        "#...#....#",
        "#........#",
        "##########",
    ]);
    let tex = TextureSet::new(vec![Texture::solid([255, 255, 255, 255]); 6]);
    let mut v = GridView::new(w.clone(), tex, cam(1.5, 2.5, 0.0));
    v.ambient = Color::BLACK;
    v.lights.push(Light3::new(Vec3::new(2.0, 2.5, 1.0), 12.0));
    let frame = render(&v, 64, 32);
    // the pillar's face toward the light is lit; the far wall behind the pillar is dark
    let centre = frame[16 * 64 + 32];
    assert!(centre[0] > 0.1, "lit pillar face {centre:?}");
    v.camera = cam(8.5, 2.5, std::f32::consts::PI);
    v.lights[0].pos = Vec3::new(2.0, 2.5, 1.0);
    let back = render(&v, 64, 32);
    // looking west from behind the pillar at its unlit side
    assert!(
        back[16 * 64 + 32][0] < 1e-3,
        "shadowed side {:?}",
        back[16 * 64 + 32]
    );
    // emissive texels glow without light
    v.lights.clear();
    v.textures.replace(vec![Texture::solid([255, 0, 0, 0]); 6]);
    let glow = render(&v, 8, 8);
    assert!(glow[4 * 8 + 4][0] > 0.99);
}

fn random_world(cells: &[u8]) -> GridWorld {
    let w = GridWorld::new(12, 12, Cell::solid(1));
    w.edit(|set| {
        for y in 1..11u32 {
            for x in 1..11u32 {
                let k = cells[(y * 12 + x) as usize];
                let c = match k % 6 {
                    0 => Cell::solid(1),
                    1 => Cell {
                        closed: 0.5,
                        ..Cell::open(0.0, 2.0, 4, 2, 3)
                    },
                    2 => Cell::open(0.5, 2.0, 5, 2, 3),
                    3 => Cell::open(0.0, 1.25, 1, 2, 3),
                    _ => Cell::open(0.0, 2.0, 1, 2, 3),
                };
                set(x, y, c);
            }
        }
    });
    w
}

fn solid_at(d: &WorldData, p: Vec3) -> bool {
    match d.get(p.x.floor() as i32, p.y.floor() as i32) {
        None => true,
        Some(c) => p.z < c.floor || p.z > c.top(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn cast_finds_the_first_solid_point(
        cells in prop::collection::vec(any::<u8>(), 144),
        ox in 1.05f32..10.95, oy in 1.05f32..10.95, oz in 0.55f32..1.2,
        yaw in 0f32..std::f32::consts::TAU, pitch in -1.2f32..1.2,
    ) {
        let w = random_world(&cells);
        w.read(|d| -> Result<(), TestCaseError> {
            let o = Vec3::new(ox, oy, oz);
            prop_assume!(!solid_at(d, o));
            let (sp, cp) = pitch.sin_cos();
            let dir = Vec3::new(yaw.cos() * cp, yaw.sin() * cp, sp);
            let hit = cast(d, o, dir, 100.0);
            prop_assert!(hit.is_some());
            let hit = hit.unwrap();
            // brute force: march in small steps until inside something solid
            let step = 0.001;
            let mut t = 0.0;
            while t < 100.0 && !solid_at(d, o + dir * (t + step)) {
                t += step;
            }
            prop_assert!((hit.t - t).abs() < 2.0 * step + 1e-3, "cast {} vs march {}", hit.t, t);
            Ok(())
        })?;
    }

    #[test]
    fn segments_block_symmetrically(
        cells in prop::collection::vec(any::<u8>(), 144),
        a in (1.1f32..10.9, 1.1f32..10.9, 0.6f32..1.1),
        b in (1.1f32..10.9, 1.1f32..10.9, 0.6f32..1.1),
    ) {
        let w = random_world(&cells);
        let (pa, pb) = (Vec3::new(a.0, a.1, a.2), Vec3::new(b.0, b.1, b.2));
        let (ab, ba) = w.read(|d| (blocked(d, pa, pb), blocked(d, pb, pa)));
        prop_assert_eq!(ab, ba);
    }

    #[test]
    fn rendering_is_deterministic(
        cells in prop::collection::vec(any::<u8>(), 144),
        yaw in 0f32..std::f32::consts::TAU,
    ) {
        let w = random_world(&cells);
        let tex = TextureSet::new(vec![Texture::from_fn(|x, y| [(x * 4) as u8, (y * 4) as u8, 90, 255]); 6]);
        let mut v = GridView::new(w, tex, ViewCamera { pos: Vec3::new(5.5, 5.5, 0.8), yaw, pitch: 0.1, fov: 1.3 });
        v.lights.push(Light3::new(Vec3::new(5.5, 5.5, 1.0), 6.0).size(0.3));
        prop_assert_eq!(render(&v, 40, 24), render(&v, 40, 24));
    }
}

#[test]
fn world_edits_log_their_rows() {
    let w = GridWorld::new(8, 8, Cell::solid(1));
    assert_eq!(w.changes_since(0), Change::All);
    assert_eq!(w.changes_since(1), Change::None);
    w.set(3, 5, Cell::open(0.0, 1.0, 1, 1, 1));
    w.set(1, 2, Cell::open(0.0, 1.0, 1, 1, 1));
    assert_eq!(w.changes_since(1), Change::Rows(2, 6));
    assert_eq!(w.changes_since(2), Change::Rows(2, 3));
}
