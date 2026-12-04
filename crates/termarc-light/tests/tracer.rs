//! The CPU light tracer: analytic cases and the properties shadows must have.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::{Color, Point, Vec2};
use termarc_light::{
    Cone, GridChange, Light, LightScene, Occluders, attenuation, blocked, cells_on_segment,
    light_at, light_map, visibility,
};

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn grid(rows: &[&str]) -> Occluders {
    let o = Occluders::new(rows[0].len() as u32, rows.len() as u32);
    o.edit(|set| {
        for (y, r) in rows.iter().enumerate() {
            for (x, c) in r.chars().enumerate() {
                set(x as u32, y as u32, c == '#');
            }
        }
    });
    o
}

#[test]
fn an_empty_room_has_exact_falloff() {
    let occ = Occluders::new(20, 20);
    let mut s = LightScene::new(occ.clone());
    s.lights.push(Light::point(v(10.0, 10.0), 8.0));
    occ.read(|d| {
        for (p, want) in [
            (v(10.0, 10.0), 1.0f32),
            (v(14.0, 10.0), (1.0f32 - 0.25) * (1.0 - 0.25)),
            (v(10.0, 4.0), (1.0f32 - 0.5625) * (1.0 - 0.5625)),
            (v(18.0, 10.0), 0.0),
            (v(19.5, 19.5), 0.0),
        ] {
            let got = light_at(&s, d, p, 0, 0);
            assert!(
                (got[0] - want).abs() < 1e-5 && got == [got[0]; 3],
                "{p:?}: {got:?} vs {want}"
            );
        }
    });
}

#[test]
fn walls_cast_shadows_and_faces_are_lit() {
    let occ = grid(&["..........", "..........", ".....#....", ".........."]);
    occ.read(|d| {
        let l = v(2.5, 2.5);
        assert!(blocked(d, l, v(8.5, 2.5)), "behind the wall");
        assert!(
            !blocked(d, l, v(5.5, 2.5)),
            "the wall's own cell (its lit face) isn't blocked"
        );
        assert!(!blocked(d, l, v(8.5, 0.5)), "above the wall");
        assert!(
            !blocked(d, v(5.5, 2.5), l),
            "a light inside a wall shines out"
        );
    });
}

#[test]
fn corners_are_grazed_but_diagonal_walls_are_sealed() {
    let lone = grid(&["....", ".#..", "....", "...."]);
    // x + y = 2 touches the wall cell (1,1) only at its corner (1,1)
    lone.read(|d| {
        assert!(
            !blocked(d, v(0.0, 2.0), v(2.0, 0.0)),
            "a lone corner is grazed"
        );
        assert!(!blocked(d, v(2.0, 0.0), v(0.0, 2.0)), "either way");
        // while x + y = 3 goes through the wall's interior
        assert!(blocked(d, v(0.0, 3.0), v(3.0, 0.0)));
    });
    let diagonal = grid(&["....", "..#.", ".#..", "...."]);
    diagonal.read(|d| {
        assert!(
            blocked(d, v(1.0, 1.0), v(3.0, 3.0)),
            "no leak between diagonal blocks"
        );
        assert!(blocked(d, v(3.0, 3.0), v(1.0, 1.0)), "either way");
    });
}

#[test]
fn cones_cut_off_outside_their_angle() {
    let l = Light::point(v(0.0, 0.0), 10.0).cone(Cone {
        direction: 0.0,
        half_angle: 0.3,
        softness: 0.1,
    });
    assert!(attenuation(&l, v(5.0, 0.0)) > 0.5);
    assert!(attenuation(&l, v(5.0, 1.0)) > 0.3, "inside the cone");
    assert_eq!(attenuation(&l, v(5.0, 5.0)), 0.0, "outside it");
    assert_eq!(attenuation(&l, v(-5.0, 0.0)), 0.0, "behind it");
    let edge = attenuation(&l, v(5.0, 5.0 * (0.35f32).tan()));
    assert!(
        edge > 0.0 && edge < attenuation(&l, v(5.0, 0.0)),
        "the soft edge fades"
    );
}

#[test]
fn soft_lights_have_penumbras() {
    let occ = grid(&[
        "....................",
        "....................",
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "....................",
        "....................",
    ]);
    let light = Light::point(v(3.5, 3.5), 30.0).size(2.0);
    occ.read(|d| {
        let mut vis: Vec<f32> = (0..7)
            .map(|y| visibility(d, &light, 16, v(16.5, y as f32 + 0.5), 16, y))
            .collect();
        assert_eq!(vis[3], 0.0, "the umbra");
        assert!(
            vis.iter().any(|&x| x > 0.0 && x < 1.0),
            "a penumbra: {vis:?}"
        );
        vis.dedup();
        assert!(vis.len() > 3, "graded, not hard: {vis:?}");
    });
}

#[test]
fn change_tracking() {
    let o = Occluders::new(10, 10);
    assert_eq!(o.changes_since(0), GridChange::All);
    assert_eq!(o.changes_since(1), GridChange::None);
    o.set(3, 4, true);
    o.set(3, 4, true);
    assert_eq!(o.version(), 2);
    o.edit(|s| {
        s(7, 1, true);
        s(5, 8, true);
    });
    assert_eq!(o.changes_since(2), GridChange::Region(5, 1, 3, 8));
    assert_eq!(o.changes_since(1), GridChange::Region(3, 1, 5, 8));
}

#[test]
fn the_map_traces_in_parallel_deterministically() {
    let occ = grid(&["..........", "...##.....", "..........", "......#..."]);
    let mut s = LightScene::new(occ);
    s.ambient = Color::rgb(10, 10, 10);
    s.lights.push(
        Light::point(v(1.5, 1.5), 9.0)
            .size(1.0)
            .color(Color::rgb(255, 128, 0)),
    );
    let at = |x: u32, y: u32| v(x as f32 + 0.5, y as f32 + 0.5);
    let a = light_map(&s, 10, 4, at);
    let b = light_map(&s, 10, 4, at);
    assert_eq!(a, b);
    s.occluders.read(|d| {
        for y in 0..4 {
            for x in 0..10 {
                assert_eq!(a[(y * 10 + x) as usize], light_at(&s, d, at(x, y), x, y));
            }
        }
    });
}

fn random_grid(w: u32, h: u32, cells: &[bool]) -> Occluders {
    let o = Occluders::new(w, h);
    o.edit(|set| {
        for (i, &c) in cells.iter().enumerate().take((w * h) as usize) {
            set(i as u32 % w, i as u32 / w, c);
        }
    });
    o
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn visibility_is_symmetric_between_cell_centres(
        cells in prop::collection::vec(prop::bool::weighted(0.3), 144),
        a in (0u32..12, 0u32..12), b in (0u32..12, 0u32..12),
    ) {
        let o = random_grid(12, 12, &cells);
        let pa = v(a.0 as f32 + 0.5, a.1 as f32 + 0.5);
        let pb = v(b.0 as f32 + 0.5, b.1 as f32 + 0.5);
        let (ab, ba) = o.read(|d| (blocked(d, pa, pb), blocked(d, pb, pa)));
        prop_assert_eq!(ab, ba);
    }

    #[test]
    fn adding_an_occluder_never_brightens_anything(
        cells in prop::collection::vec(prop::bool::weighted(0.2), 100),
        extra in (0u32..10, 0u32..10),
        lx in 0.5f32..9.5, ly in 0.5f32..9.5, size in 0f32..2.0,
    ) {
        let o = random_grid(10, 10, &cells);
        let mut s = LightScene::new(o.clone());
        s.lights.push(Light::point(v(lx, ly), 12.0).size(size));
        let at = |x: u32, y: u32| v(x as f32 + 0.5, y as f32 + 0.5);
        let before = light_map(&s, 10, 10, at);
        o.set(extra.0, extra.1, true);
        let after = light_map(&s, 10, 10, at);
        for (i, (a, b)) in after.iter().zip(&before).enumerate() {
            prop_assert!(a[0] <= b[0] + 1e-6, "texel {} got brighter", i);
        }
    }

    #[test]
    fn the_walk_visits_a_connected_path_of_cells(
        a in (0f32..20.0, 0f32..20.0), b in (0f32..20.0, 0f32..20.0),
    ) {
        let cells = cells_on_segment(v(a.0, a.1), v(b.0, b.1));
        prop_assert_eq!(cells[0], Point::new(a.0.floor() as i32, a.1.floor() as i32));
        prop_assert_eq!(*cells.last().unwrap(), Point::new(b.0.floor() as i32, b.1.floor() as i32));
        for w in cells.windows(2) {
            let d = w[1] - w[0];
            prop_assert!(d.x.abs() <= 1 && d.y.abs() <= 1 && (d.x != 0 || d.y != 0), "{:?}", w);
        }
        // every sampled point of the segment lies in a visited cell (none skipped)
        for i in 0..=200 {
            let t = i as f32 / 200.0;
            let p = v(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let c = p.floor_point();
            let near = cells.iter().any(|q| (q.x - c.x).abs() <= 0 && (q.y - c.y).abs() <= 0);
            let on_edge = (p.x - p.x.round()).abs() < 1e-3 || (p.y - p.y.round()).abs() < 1e-3;
            prop_assert!(near || on_edge, "{:?} (cell {:?}) not visited", p, c);
        }
    }
}

#[test]
fn corner_ties_are_the_same_both_ways() {
    // found by the symmetry proptest: this segment passes exactly through grid corners
    let o = Occluders::new(12, 12);
    o.set(6, 8, true);
    let (a, b) = (v(4.5, 4.5), v(6.5, 10.5));
    o.read(|d| assert_eq!(blocked(d, a, b), blocked(d, b, a)));
}

#[test]
fn every_pair_of_cell_centres_is_symmetric() {
    let mut rng = termarc_core::Rng::with_stream(7, 0);
    for _ in 0..20 {
        let o = Occluders::new(12, 12);
        o.edit(|set| {
            for y in 0..12 {
                for x in 0..12 {
                    set(x, y, rng.range(0, 10) < 3);
                }
            }
        });
        o.read(|d| {
            for a in 0..144 {
                for b in a + 1..144 {
                    let pa = v((a % 12) as f32 + 0.5, (a / 12) as f32 + 0.5);
                    let pb = v((b % 12) as f32 + 0.5, (b / 12) as f32 + 0.5);
                    assert_eq!(blocked(d, pa, pb), blocked(d, pb, pa), "{pa:?} {pb:?}");
                }
            }
        });
    }
}
