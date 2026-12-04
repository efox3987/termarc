//! H0 baseline: what today's engine costs at horde scale, before the stress-test work.
//! `cargo run -p hollowreach --release --example baseline`
//!
//! - ECS: integrate and seek for N enemies (no neighbour queries)
//! - Crowd separation by brute force, O(N²): why `termarc-spatial` is needed
//! - The CPU grid caster drawing N billboards at 160×92 (the terminal 3D path today)

use std::time::Instant;

use termarc::prelude::*;
use termarc::render::raycast::{
    Cell, GridView, GridWorld, Sprite, Texture, TextureSet, Vec3, ViewCamera, render,
};

#[derive(Clone, Copy)]
struct Pos(Vec2);
#[derive(Clone, Copy)]
struct Vel(Vec2);

fn time<R>(reps: u32, mut f: impl FnMut() -> R) -> f64 {
    let _ = f();
    let t = Instant::now();
    for _ in 0..reps {
        std::hint::black_box(f());
    }
    t.elapsed().as_secs_f64() * 1000.0 / f64::from(reps)
}

fn ecs(n: usize) -> (f64, f64) {
    let mut w = World::new();
    let mut rng = Rng::seed_from_u64(1);
    for _ in 0..n {
        let p = Vec2::new(rng.next_f32() * 80.0 - 40.0, rng.next_f32() * 80.0 - 40.0);
        w.spawn((Pos(p), Vel(Vec2::ZERO)));
    }
    let player = Vec2::new(0.0, 0.0);
    let step = time(50, || {
        for (p, v) in w.query::<(&mut Pos, &mut Vel)>().iter() {
            let to = player - p.0;
            let d = to.length().max(1e-3);
            v.0 = to / d * 5.0;
            p.0 += v.0 * (1.0 / 60.0);
        }
    });
    let sep = time(if n > 2000 { 3 } else { 10 }, || {
        let ps: Vec<Vec2> = w.query::<&Pos>().iter().map(|p| p.0).collect();
        let mut push = vec![Vec2::ZERO; ps.len()];
        for i in 0..ps.len() {
            for j in 0..ps.len() {
                let d = ps[i] - ps[j];
                let l2 = d.length_sq();
                if i != j && l2 < 1.0 && l2 > 1e-6 {
                    push[i] += d / l2.sqrt();
                }
            }
        }
        push.len()
    });
    (step, sep)
}

fn caster(sprites: usize) -> f64 {
    let world = GridWorld::new(64, 64, Cell::solid(1));
    world.edit(|set| {
        for y in 1..63u32 {
            for x in 1..63u32 {
                set(x, y, Cell::open(0.0, 3.0, 1, 2, 3));
            }
        }
    });
    let tex = TextureSet::new(
        (0..5)
            .map(|i| {
                Texture::from_fn(|x, y| {
                    [
                        (x * 4) as u8,
                        (y * 4) as u8,
                        50 * i as u8,
                        if (x + y) % 7 == 0 { 0 } else { 255 },
                    ]
                })
            })
            .collect(),
    );
    let mut v = GridView::new(
        world,
        tex,
        ViewCamera {
            pos: Vec3::new(32.0, 4.0, 1.4),
            yaw: 1.57,
            pitch: -0.1,
            fov: 1.4,
        },
    );
    let mut rng = Rng::seed_from_u64(2);
    for _ in 0..sprites {
        v.sprites.push(Sprite {
            pos: Vec3::new(
                2.0 + rng.next_f32() * 60.0,
                6.0 + rng.next_f32() * 56.0,
                0.0,
            ),
            width: 0.8,
            height: 1.6,
            tex: 4,
            tint: Color::WHITE,
            bright: false,
        });
    }
    v.shadows = false;
    time(5, || render(&v, 160, 92).len())
}

fn main() {
    println!("| enemies | ECS seek step | brute-force separation |");
    println!("|---|---|---|");
    for n in [500, 1000, 3000, 6000] {
        let (s, sep) = ecs(n);
        println!("| {n} | {s:.3} ms | {sep:.1} ms |");
    }
    println!();
    println!("| billboards | CPU caster 160×92 |");
    println!("|---|---|");
    for n in [0, 500, 2000, 5000] {
        println!("| {n} | {:.1} ms |", caster(n));
    }
}
