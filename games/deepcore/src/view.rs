//! Drawing: the 3D view (a grid-world cast) above a two-row HUD, plus the crosshair and
//! messages.

use termarc::prelude::*;
use termarc::render::raycast::{Fog, GridView, Light3, Sprite, Vec3, ViewCamera};

use crate::level::{Key, Thing};
use crate::player::Player;
use crate::textures as tex;
use crate::world::Deck;
use crate::{GameState, Toast};

/// Horizontal field of view (radians).
pub const FOV: f32 = 1.45;
/// Rows of HUD under the view.
pub const HUD_ROWS: u16 = 2;

const HUD_BG: Color = Color::rgb(22, 22, 28);
const HUD_TEXT: Color = Color::rgb(210, 210, 200);
const HUD_DIM: Color = Color::rgb(110, 110, 120);

/// The colour of a keycard.
pub fn key_color(k: Key) -> Color {
    match k {
        Key::Red => Color::rgb(255, 70, 60),
        Key::Blue => Color::rgb(70, 140, 255),
        Key::Yellow => Color::rgb(255, 220, 50),
    }
}

fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let mut d = (b - a) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    a + d * t
}

/// The view of the deck from the player, between the last two steps by `alpha`.
pub fn grid_view(w: &World, alpha: f32) -> GridView {
    let deck = w.resource::<Deck>();
    let p = *w.resource::<Player>();
    let a = alpha.clamp(0.0, 1.0);
    let pos = p.prev.0.lerp(p.pos, a);
    let yaw = lerp_angle(p.prev.1, p.yaw, a);
    let eye = p.prev.2 + (p.eye_z() - p.prev.2) * a;
    let mut v = GridView::new(
        deck.world.clone(),
        deck.textures.clone(),
        ViewCamera {
            pos: Vec3::at(pos, eye),
            yaw,
            pitch: p.pitch,
            fov: FOV,
        },
    );
    v.ambient = Color::rgb(46, 46, 56);
    v.fog = Fog {
        color: Color::rgb(6, 6, 10),
        density: 0.07,
    };
    v.samples = 8;
    for l in &deck.level.lamps {
        let ceil = deck.world.cell(l.x, l.y).map_or(1.5, |c| c.ceil);
        v.lights.push(
            Light3::new(
                Vec3::new(l.x as f32 + 0.5, l.y as f32 + 0.5, ceil - 0.12),
                7.0,
            )
            .color(Color::rgb(255, 226, 180))
            .intensity(1.3)
            .size(0.18),
        );
    }
    for e in &deck.level.exits {
        v.lights.push(
            Light3::new(Vec3::new(e.x as f32 + 0.5, e.y as f32 + 0.5, 0.3), 3.5)
                .color(Color::rgb(80, 255, 150))
                .intensity(1.0),
        );
    }
    // a dim lantern so corners are never pitch black
    v.lights.push(
        Light3::new(Vec3::at(pos, eye + 0.1), 4.5)
            .color(Color::rgb(200, 210, 255))
            .intensity(0.45),
    );
    // keycards not yet taken
    for (t, at) in &deck.level.things {
        if let Thing::Keycard(k) = t
            && !p.keys[*k as usize]
        {
            v.sprites.push(Sprite {
                pos: Vec3::new(at.x as f32 + 0.5, at.y as f32 + 0.5, 0.15),
                width: 0.35,
                height: 0.3,
                tex: tex::DOOR_KEY[*k as usize],
                tint: Color::WHITE,
                bright: true,
            });
        }
    }
    v
}

/// `Render` system.
pub fn draw(w: &mut World) {
    let size = w.resource::<Viewport>().size;
    let alpha = w.resource::<Time>().alpha;
    let pixels = w.get_resource::<Capabilities>().is_some_and(|c| c.pixels);
    let state = *w.resource::<State<GameState>>().get();
    let view_h = size.h.saturating_sub(HUD_ROWS);
    let view = grid_view(w, alpha);
    let (name, deck_n) = {
        let d = w.resource::<Deck>();
        (d.level.name.clone(), d.n)
    };
    let p = *w.resource::<Player>();
    let toast = w.resource::<Toast>().clone();
    let mut frame = w.resource_mut::<Frame>();
    let (fw, vh) = (f32::from(size.w), f32::from(view_h));
    if view_h > 0 && size.w > 0 {
        frame
            .layer_clipped(0, Rect::new(0, 0, i32::from(size.w), i32::from(view_h)))
            .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
            .grid_view(view, Vec2::ZERO, Vec2::new(fw, vh));
        // crosshair
        let c = Vec2::new(fw / 2.0, vh / 2.0);
        if pixels {
            let mut l = frame.layer(1);
            l.pixel_space(PixelSpace::cells(PixelFallback::HalfBlock));
            let line = |a: Vec2, b: Vec2| Shape::Line {
                a,
                b,
                width: 0.06,
                cap: Cap::Round,
            };
            for (a, b) in [
                (c + Vec2::new(-0.55, 0.0), c + Vec2::new(-0.18, 0.0)),
                (c + Vec2::new(0.18, 0.0), c + Vec2::new(0.55, 0.0)),
                (c + Vec2::new(0.0, -0.28), c + Vec2::new(0.0, -0.09)),
                (c + Vec2::new(0.0, 0.09), c + Vec2::new(0.0, 0.28)),
            ] {
                l.shape_alpha(line(a, b), Color::rgb(230, 240, 230), 200);
            }
        } else {
            frame.layer(1).glyph(
                Point::new(i32::from(size.w) / 2, i32::from(view_h) / 2),
                Glyph::new('+').fg(Color::rgb(230, 240, 230)),
            );
        }
    }
    // HUD
    let mut l = frame.layer(5);
    let hud = Rect::new(0, i32::from(view_h), i32::from(size.w), i32::from(HUD_ROWS));
    l.fill(hud, Glyph::new(' ').bg(HUD_BG));
    l.text(
        Point::new(1, i32::from(view_h)),
        "─".repeat(usize::from(size.w).saturating_sub(2)),
        Style::fg(Color::rgb(60, 60, 72)).on(HUD_BG),
    );
    let row = i32::from(view_h) + 1;
    let mut x = 1;
    let mut put = |l: &mut LayerMut<'_>, s: &str, c: Color| {
        l.text(Point::new(x, row), s, Style::fg(c).on(HUD_BG));
        x += s.chars().count() as i32;
    };
    put(&mut l, "HEALTH ", HUD_DIM);
    put(&mut l, "100", HUD_TEXT);
    put(&mut l, "   KEYS ", HUD_DIM);
    for k in Key::ALL {
        let held = p.keys[k as usize];
        put(
            &mut l,
            if held { "■ " } else { "· " },
            if held { key_color(k) } else { HUD_DIM },
        );
    }
    put(
        &mut l,
        &format!("  DECK {deck_n} · {}", name.to_uppercase()),
        HUD_DIM,
    );
    if toast.time > 0.0 {
        let t = format!(" {} ", toast.text);
        let tx = (i32::from(size.w) - t.chars().count() as i32).max(0) / 2;
        l.text(
            Point::new(tx, 0),
            t,
            Style::fg(Color::rgb(255, 230, 160)).on(Color::rgb(30, 24, 18)),
        );
    }
    if state == GameState::Paused {
        let t = " PAUSED · p to resume · x to quit ";
        let tx = (i32::from(size.w) - t.chars().count() as i32).max(0) / 2;
        l.text(
            Point::new(tx, i32::from(view_h) / 2 - 2),
            t,
            Style::fg(Color::WHITE).on(Color::rgb(40, 40, 60)),
        );
    }
}
