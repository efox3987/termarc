//! Ray-traced cave lighting: the rock casts shadows, the ship carries a headlamp, the engine
//! glows when it fires, pads and miners' lamps glow, and blasts flash. Purely visual: nothing
//! here feeds back into gameplay or the replay hash.
//!
//! On by default with real pixels; `--lighting` turns it on in the terminal (lit cells,
//! quantised colours), `--no-lighting` turns it off.

use termarc::prelude::*;
use termarc::render::light::{Cone, Light, LightScene, Occluders};

use crate::camera::Camera;
use crate::level::{Level, PadKind};
use crate::rescue::Miner;
use crate::ship::Ship;
use crate::ui::pad_color;

/// Whether to light the cave (a resource; when absent, lighting is on with real pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lighting(pub bool);

/// Recent blasts, for flashes (render-only; fed by `charges::detonate`).
#[derive(Clone, Debug, Default)]
pub struct Flashes(pub Vec<(Vec2, f32)>);

/// How long a blast flash lasts (seconds).
pub const FLASH: f32 = 0.4;

/// Whether lighting is on for this world.
pub fn enabled(w: &World) -> bool {
    match w.get_resource::<Lighting>() {
        Some(l) => l.0,
        None => w.get_resource::<Capabilities>().is_some_and(|c| c.pixels),
    }
}

/// Note a blast at `at` (call from gameplay; harmless if lighting is off).
pub fn flash(w: &mut World, at: Vec2) {
    let now = w.resource::<Time>().elapsed.as_secs_f32();
    if w.get_resource::<Flashes>().is_none() {
        w.insert_resource(Flashes::default());
    }
    let mut f = w.resource_mut::<Flashes>();
    f.0.retain(|(_, t)| now - t < FLASH);
    f.0.push((at, now));
}

/// The terrain as light occluders, kept in step with [`Terrain`] (a resource).
pub struct TerrainOccluders(pub Occluders);

/// Bring the occluders up to date around the view (all of it when new). Rock and bedrock
/// block light.
pub fn sync_occluders(w: &mut World, cam: Camera, view: Size) -> Occluders {
    let (tw, th) = {
        let t = w.resource::<Terrain>();
        (t.width() as u32, t.height() as u32)
    };
    let stale = w
        .get_resource::<TerrainOccluders>()
        .is_none_or(|o| o.0.size() != (tw, th));
    if stale {
        w.insert_resource(TerrainOccluders(Occluders::new(tw, th)));
    }
    let occ = w.resource::<TerrainOccluders>().0.clone();
    let t = w.resource::<Terrain>();
    // light reaches a little beyond the view, so do the shadows that shape it
    let m = 48;
    let (x0, y0, x1, y1) = if stale {
        (0, 0, tw as i32, th as i32)
    } else {
        (
            (cam.x - m).max(0),
            (cam.y - m).max(0),
            (cam.x + i32::from(view.w) + m).min(tw as i32),
            (cam.y + i32::from(view.h) + m).min(th as i32),
        )
    };
    occ.edit(|set| {
        for y in y0..y1 {
            for x in x0..x1 {
                set(x as u32, y as u32, t.is_solid(Point::new(x, y)));
            }
        }
    });
    occ
}

/// The light scene for this frame, in world dots.
pub fn scene(
    w: &mut World,
    cam: Camera,
    view: Size,
    ship: Option<(RigidBody, Ship)>,
    alpha: f32,
) -> LightScene {
    let occ = sync_occluders(w, cam, view);
    let now = w.resource::<Time>().elapsed.as_secs_f32();
    let world_h = w.resource::<Terrain>().height().max(1) as f32;
    let mut s = LightScene::new(occ);
    // dimmer the deeper the view
    let depth = ((cam.y as f32 + f32::from(view.h) / 2.0) / world_h).clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * depth).round() as u8;
    s.ambient = Color::rgb(mix(130, 48), mix(122, 44), mix(140, 62));
    s.samples = 12;
    if let Some((b, sh)) = ship {
        let (pos, angle) = b.interpolated(alpha);
        let nose = Vec2::new(0.0, -1.0).rotate(angle);
        let heading = nose.y.atan2(nose.x);
        s.lights.push(
            Light::point(pos + nose * 4.0, 70.0)
                .color(Color::rgb(255, 244, 220))
                .intensity(1.5)
                .size(0.8)
                .cone(Cone {
                    direction: heading,
                    half_angle: 0.38,
                    softness: 0.25,
                }),
        );
        // a soft lamp around the ship so its surroundings never go black
        s.lights.push(
            Light::point(pos, 16.0)
                .color(Color::rgb(170, 180, 210))
                .intensity(0.5)
                .size(1.0),
        );
        if sh.thrusting {
            let flicker = 0.8 + 0.2 * (now * 53.0).sin() * (now * 31.0).cos();
            s.lights.push(
                Light::point(pos - nose * 5.0, 26.0)
                    .color(Color::rgb(255, 150, 60))
                    .intensity(1.4 * flicker)
                    .size(1.2),
            );
        }
    }
    for (b, _) in w.query::<(&RigidBody, &crate::charges::Charge)>().iter() {
        let (pos, _) = b.interpolated(alpha);
        let blink = if (now * 6.0).fract() < 0.5 { 1.0 } else { 0.35 };
        s.lights.push(
            Light::point(pos, 12.0)
                .color(Color::rgb(255, 70, 50))
                .intensity(blink),
        );
    }
    if let Some(f) = w.get_resource::<Flashes>() {
        for &(at, t) in &f.0 {
            let k = 1.0 - (now - t) / FLASH;
            if k > 0.0 {
                s.lights.push(
                    Light::point(at, 50.0)
                        .color(Color::rgb(255, 220, 160))
                        .intensity(3.0 * k * k)
                        .size(2.0),
                );
            }
        }
    }
    {
        let level = w.resource::<Level>();
        for pad in &level.pads {
            let at = Vec2::new(pad.x as f32 + 0.5, pad.top as f32 - 1.5);
            let pulse = if pad.kind == PadKind::Target {
                0.8 + 0.2 * (now * 2.5).sin()
            } else {
                0.75
            };
            s.lights.push(
                Light::point(at, 18.0)
                    .color(pad_color(pad.kind))
                    .intensity(pulse)
                    .size(1.5),
            );
        }
        for m in w.query::<&Miner>().iter() {
            let top = level.pads[m.pad].top as f32;
            s.lights.push(
                Light::point(Vec2::new(m.x + 0.5, top - 3.0), 10.0)
                    .color(Color::rgb(255, 210, 120))
                    .intensity(0.9),
            );
        }
    }
    // only lights that can reach the view
    let (lo, hi) = (
        Vec2::new(cam.x as f32, cam.y as f32),
        Vec2::new(
            (cam.x + i32::from(view.w)) as f32,
            (cam.y + i32::from(view.h)) as f32,
        ),
    );
    s.lights.retain(|l| {
        let q = Vec2::new(l.pos.x.clamp(lo.x, hi.x), l.pos.y.clamp(lo.y, hi.y));
        q.distance(l.pos) < l.radius
    });
    s
}

/// Light the world view: everything drawn on layers below 5 (the HUD), rows 1 and down.
pub fn draw(
    w: &mut World,
    size: Size,
    view: Size,
    cam: Camera,
    ship: Option<(RigidBody, Ship)>,
    alpha: f32,
) {
    if !enabled(w) {
        return;
    }
    let scene = scene(w, cam, view, ship, alpha);
    let space =
        PixelSpace::braille_dots().at(Vec2::new(-cam.x as f32 / 2.0, 1.0 - cam.y as f32 / 4.0));
    let mut frame = w.resource_mut::<Frame>();
    frame
        .layer_clipped(1, Rect::new(0, 1, i32::from(size.w), i32::from(size.h) - 1))
        .pixel_space(space)
        .light(scene);
}
