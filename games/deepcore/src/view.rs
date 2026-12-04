//! Drawing: the 3D view (a grid-world cast) above a two-row HUD, plus the crosshair and
//! messages.

use termarc::prelude::*;
use termarc::render::raycast::{Fog, GridView, Light3, Sprite, Vec3, ViewCamera};

use crate::combat::{Arsenal, Shot, Shots, Weapon};
use crate::enemies::Enemies;
use crate::game::Tally;
use crate::items::{self, Pickups};
use crate::level::{Key, Thing};
use crate::player::Player;
use crate::progress::{HighScores, Session};
use crate::sprites::id;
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
    v.ambient = deck.level.ambient;
    v.fog = Fog {
        color: deck.level.fog.0,
        density: deck.level.fog.1,
    };
    // red emergency strobes: on for a third of each cycle
    let now = w.resource::<Time>().elapsed.as_secs_f32();
    if (now * 1.2).fract() < 0.35 {
        for s in &deck.level.strobes {
            let ceil = deck.world.cell(s.x, s.y).map_or(1.5, |c| c.ceil);
            v.lights.push(
                Light3::new(
                    Vec3::new(s.x as f32 + 0.5, s.y as f32 + 0.5, ceil - 0.2),
                    6.0,
                )
                .color(Color::rgb(255, 40, 30))
                .intensity(1.6),
            );
        }
    }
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
    // creatures (hurt ones flash white for a moment)
    for e in &w.resource::<Enemies>().0 {
        let st = e.kind.stats();
        let (wd, ht) = if e.alive() {
            st.size
        } else {
            (st.size.0 * 1.1, st.size.1 * 0.5)
        };
        let flash = e.alive() && e.hurt < 0.08;
        v.sprites.push(Sprite {
            pos: Vec3::at(e.pos, e.z),
            width: wd,
            height: ht,
            tex: e.frame(),
            tint: if flash {
                Color::rgb(255, 255, 255)
            } else {
                Color::rgb(235, 230, 225)
            },
            bright: flash,
        });
    }
    // pickups bob gently
    let t = w.resource::<Time>().elapsed.as_secs_f32();
    for (i, it) in w
        .resource::<Pickups>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, i)| !i.taken)
    {
        let bob = 0.04 * (t * 2.5 + i as f32).sin();
        let key = matches!(it.thing, Thing::Keycard(_));
        v.sprites.push(Sprite {
            pos: Vec3::at(it.pos, 0.02 + bob.max(0.0)),
            width: 0.5,
            height: 0.5,
            tex: items::sprite(it.thing),
            tint: Color::WHITE,
            bright: key,
        });
    }
    // projectiles and blasts glow
    let shots = w.resource::<Shots>();
    for s in &shots.flying {
        let (tex, size, color) = match s.kind {
            Shot::Acid => (id::ACID, 0.3, Color::rgb(150, 255, 80)),
            Shot::Arc => (id::ARC, 0.22, Color::rgb(140, 200, 255)),
            Shot::Charge => (id::CHARGE, 0.2, Color::rgb(255, 160, 80)),
        };
        v.sprites.push(Sprite {
            pos: Vec3::new(s.pos.x, s.pos.y, s.pos.z - size / 2.0),
            width: size,
            height: size,
            tex,
            tint: Color::WHITE,
            bright: true,
        });
        v.lights
            .push(Light3::new(s.pos, 3.0).color(color).intensity(0.9));
    }
    for f in &shots.flashes {
        let k = 1.0 - f.age / 0.5;
        let size = f.radius * (0.5 + f.age * 1.5);
        v.sprites.push(Sprite {
            pos: Vec3::new(f.pos.x, f.pos.y, (f.pos.z - size / 2.0).max(0.0)),
            width: size,
            height: size,
            tex: id::BLAST,
            tint: Color::rgb(255, (200.0 * k) as u8 + 40, (120.0 * k) as u8),
            bright: true,
        });
        v.lights.push(
            Light3::new(f.pos + Vec3::new(0.0, 0.0, 0.3), 7.0)
                .color(Color::rgb(255, 190, 110))
                .intensity(3.0 * k * k)
                .size(0.3),
        );
    }
    drop(shots);
    // the muzzle flash lights the room for a moment
    let a = *w.resource::<Arsenal>();
    if a.since_shot < 0.07 {
        let color = if a.current == Weapon::ArcCutter {
            Color::rgb(140, 200, 255)
        } else {
            Color::rgb(255, 210, 140)
        };
        v.lights.push(
            Light3::new(Vec3::at(pos + p.forward() * 0.4, eye), 6.0)
                .color(color)
                .intensity(1.6),
        );
    }
    // a hit tints everything red for a moment
    let since = p.vitals.since_hit;
    if since < 0.4 {
        let k = 1.0 - since / 0.4;
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * k) as u8;
        let (ar, ag, ab) = deck.level.ambient.to_rgb().unwrap_or((46, 46, 56));
        let (fr, fg, fb) = deck.level.fog.0.to_rgb().unwrap_or((6, 6, 10));
        v.ambient = Color::rgb(mix(ar, 200), mix(ag, 30), mix(ab, 30));
        v.fog.color = Color::rgb(mix(fr, 90), fg, fb);
    }
    v
}

/// `Render` system.
pub fn draw(w: &mut World) {
    if *w.resource::<State<GameState>>().get() == GameState::Title {
        draw_title(w);
        return;
    }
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
    let arsenal = *w.resource::<Arsenal>();
    let tally = *w.resource::<Tally>();
    let session = *w.resource::<Session>();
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
    // the weapon in hand (shapes: real pixels on the GPU, half-blocks in a terminal)
    if view_h > 4 && size.w > 10 {
        draw_weapon(
            &mut frame,
            arsenal,
            p.bob,
            p.vel.length(),
            Vec2::new(fw / 2.0, vh),
        );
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
    let health = p.vitals.health.max(0);
    let hc = if health > 50 {
        HUD_TEXT
    } else if health > 25 {
        Color::rgb(255, 200, 80)
    } else {
        Color::rgb(255, 80, 70)
    };
    put(&mut l, "HEALTH ", HUD_DIM);
    put(&mut l, &format!("{health:<3}"), hc);
    put(&mut l, "  ARMOUR ", HUD_DIM);
    put(
        &mut l,
        &format!("{:<3}", p.vitals.armour),
        Color::rgb(140, 190, 255),
    );
    let label = if size.w >= 100 {
        arsenal.current.name()
    } else {
        arsenal.current.ammo_name()
    };
    put(&mut l, &format!("  {label} "), HUD_DIM);
    put(
        &mut l,
        &format!("{}", arsenal.ammo[arsenal.current as usize]),
        HUD_TEXT,
    );
    put(&mut l, "   KEYS ", HUD_DIM);
    for k in Key::ALL {
        let held = p.keys[k as usize];
        put(
            &mut l,
            if held { "■ " } else { "· " },
            if held { key_color(k) } else { HUD_DIM },
        );
    }
    put(&mut l, "  SCORE ", HUD_DIM);
    put(&mut l, &session.score.to_string(), HUD_TEXT);
    if session.arena {
        put(&mut l, &format!("  WAVE {}", session.wave), HUD_DIM);
    }
    put(
        &mut l,
        &if size.w >= 110 {
            format!("  DECK {deck_n} · {}", name.to_uppercase())
        } else {
            format!("  {}", name.to_uppercase())
        },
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
    if state == GameState::DeckClear {
        let lines = [
            format!(" DECK {deck_n} CLEAR · {} ", name.to_uppercase()),
            format!(
                " kills {}/{}   secrets {}/{}   time {}:{:02} ",
                tally.kills,
                tally.total,
                tally.found,
                tally.secrets,
                tally.time as u32 / 60,
                tally.time as u32 % 60
            ),
            " Enter to take the lift down ".to_string(),
        ];
        for (i, t) in lines.iter().enumerate() {
            let tx = (i32::from(size.w) - t.chars().count() as i32).max(0) / 2;
            l.text(
                Point::new(tx, i32::from(view_h) / 2 - 3 + i as i32),
                t,
                Style::fg(Color::WHITE).on(Color::rgb(20, 60, 40)),
            );
        }
    }
    if state == GameState::Victory {
        let lines = [
            " THE CORE IS SILENT ",
            " The station is quiet again. For now. ",
            " Esc for the title · x to quit ",
        ];
        for (i, t) in lines.iter().enumerate() {
            let tx = (i32::from(size.w) - t.chars().count() as i32).max(0) / 2;
            l.text(
                Point::new(tx, i32::from(view_h) / 2 - 3 + i as i32),
                *t,
                Style::fg(Color::WHITE).on(Color::rgb(60, 30, 50)),
            );
        }
    }
    if state == GameState::Dead {
        let t = if session.arena {
            " YOU DIED · Enter for the title ".to_string()
        } else {
            " YOU DIED · Enter to retry the deck · Esc to end the run ".to_string()
        };
        let t = t.as_str();
        let tx = (i32::from(size.w) - t.chars().count() as i32).max(0) / 2;
        l.text(
            Point::new(tx, i32::from(view_h) / 2 - 2),
            t,
            Style::fg(Color::WHITE).on(Color::rgb(110, 20, 20)),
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

/// Draw the weapon in hand at the bottom centre of the view (`base` in cells).
fn draw_weapon(frame: &mut Frame, a: Arsenal, bob: f32, speed: f32, base: Vec2) {
    let mut l = frame.layer(2);
    l.pixel_space(PixelSpace::cells(PixelFallback::HalfBlock));
    // sway with walking; kick back after a shot
    let sway =
        Vec2::new((bob * 0.5).sin() * 0.25, (bob.sin() * 0.12).abs()) * (speed / 4.0).min(1.0);
    let kick = (1.0 - a.since_shot / 0.15).max(0.0);
    // sized to the view: about a third of its height
    let k = (base.y / 8.0).max(1.0);
    let o = base + sway * k + Vec2::new(1.5 * k, 0.5 * kick * k);
    let rect = |min: Vec2, max: Vec2, r: f32| Shape::Rect {
        min,
        max,
        radius: r,
        stroke: None,
    };
    let dark = Color::rgb(46, 48, 56);
    let mid = Color::rgb(92, 96, 108);
    let (len, wide, accent) = match a.current {
        Weapon::Pistol => (2.2 * k, 0.55 * k, Color::rgb(200, 120, 60)),
        Weapon::Scattergun => (2.6 * k, 0.8 * k, Color::rgb(160, 60, 40)),
        Weapon::ArcCutter => (2.4 * k, 0.7 * k, Color::rgb(120, 200, 255)),
        Weapon::Launcher => (2.5 * k, 0.95 * k, Color::rgb(255, 200, 60)),
    };
    // the barrel runs up into the view from the bottom
    l.shape(
        rect(o + Vec2::new(-wide, -len), o + Vec2::new(wide, 0.2), 0.2),
        dark,
    );
    l.shape(
        rect(
            o + Vec2::new(-wide * 0.6, -len),
            o + Vec2::new(wide * 0.6, -len * 0.4),
            0.15,
        ),
        mid,
    );
    l.shape(
        rect(
            o + Vec2::new(-wide * 0.35, -len * 0.75),
            o + Vec2::new(wide * 0.35, -len * 0.6),
            0.1,
        ),
        accent,
    );
    if a.since_shot < 0.06 {
        let tip = o + Vec2::new(0.0, -len - 0.4 * k);
        let flash = if a.current == Weapon::ArcCutter {
            Color::rgb(160, 220, 255)
        } else {
            Color::rgb(255, 220, 140)
        };
        l.shape_alpha(
            Shape::Disc {
                center: tip,
                radius: 0.7 * k,
            },
            flash,
            220,
        );
        l.shape(
            Shape::Disc {
                center: tip,
                radius: 0.3 * k,
            },
            Color::rgb(255, 250, 230),
        );
    }
}

/// The block-letter logo.
const LOGO: [&str; 4] = [
    "█▀▀▄ █▀▀▀ █▀▀▀ █▀▀▄ ▄▀▀▀ ▄▀▀▄ █▀▀▄ █▀▀▀",
    "█  █ █▄▄  █▄▄  █▄▄▀ █    █  █ █▄▄▀ █▄▄ ",
    "█  █ █    █    █    █    █  █ █ ▀▄ █   ",
    "█▄▄▀ █▄▄▄ █▄▄▄ █    ▀▄▄▄ ▀▄▄▀ █  █ █▄▄▄",
];

/// The title screen: deck 1 turning slowly behind the logo, the menu and the best runs.
fn draw_title(w: &mut World) {
    let size = w.resource::<Viewport>().size;
    let t = w.resource::<Time>().elapsed.as_secs_f32();
    let session = *w.resource::<Session>();
    let scores = w.resource::<HighScores>().clone();
    let mut view = grid_view(w, 1.0);
    view.camera.yaw = t * 0.12;
    view.camera.pitch = 0.08;
    // dim it, so the text reads
    view.ambient = Color::rgb(28, 26, 34);
    view.lights.retain(|l| l.radius > 5.0);
    view.sprites.clear();
    let mut frame = w.resource_mut::<Frame>();
    let (fw, fh) = (f32::from(size.w), f32::from(size.h));
    frame
        .layer(0)
        .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
        .grid_view(view, Vec2::ZERO, Vec2::new(fw, fh));
    let mut l = frame.layer(5);
    let top = (i32::from(size.h) / 2 - 9).max(0);
    let centre = |l: &mut LayerMut<'_>, y: i32, s: &str, st: Style| {
        let x = (i32::from(size.w) - s.chars().count() as i32).max(0) / 2;
        l.text(Point::new(x, y), s, st);
    };
    for (i, row) in LOGO.iter().enumerate() {
        let k = i as f32 / 3.0;
        let c = Color::rgb(255, (200.0 - 90.0 * k) as u8, (90.0 - 50.0 * k) as u8);
        centre(&mut l, top + i as i32, row, Style::fg(c));
    }
    let dim = Style::fg(Color::rgb(170, 170, 180));
    centre(&mut l, top + 5, "the station is not empty", dim);
    let menu = Style::fg(Color::WHITE).on(Color::rgb(30, 30, 40));
    centre(
        &mut l,
        top + 7,
        " Enter  descend          a  the arena ",
        menu,
    );
    centre(
        &mut l,
        top + 8,
        &format!(
            " d  difficulty: {:<6}   x  quit       ",
            session.difficulty.name()
        ),
        menu,
    );
    centre(
        &mut l,
        top + 10,
        "move WASD/arrows · turn Q/E/mouse · fire Space/F/click · 1-4 weapons",
        dim,
    );
    if !scores.entries.is_empty() {
        centre(
            &mut l,
            top + 12,
            "BEST RUNS",
            Style::fg(Color::rgb(255, 210, 120)),
        );
        for (i, e) in scores.entries.iter().enumerate() {
            let place = if e.deck == 0 {
                format!("arena wave {}", e.wave)
            } else {
                format!("deck {}", e.deck)
            };
            let line = format!("{:>8}  {:<14} {:<6}", e.score, place, e.difficulty.name());
            let st = if scores.last == Some(i) {
                Style::fg(Color::rgb(255, 230, 140))
            } else {
                dim
            };
            centre(&mut l, top + 13 + i as i32, &line, st);
        }
    }
}
