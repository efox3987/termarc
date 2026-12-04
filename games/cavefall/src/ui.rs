//! Drawing: the cave in Braille under a one-row HUD, plus overlays for each screen.

use termarc::prelude::*;
use termarc::render::ui as widgets;

use crate::camera::Camera;
use crate::level::{Level, PadKind};
use crate::progress::HighScores;
use crate::rescue::{CAPACITY, Miner, Rescue, Toast};
use crate::ship::{OUTLINE, Ship, tuning};
use crate::{GameState, Session};

/// Rock colour.
pub const ROCK: Color = Color::rgb(150, 115, 80);
/// Cracked rock in a plug (blastable, and it should look it).
pub const CRACKED: Color = Color::rgb(200, 95, 60);
/// A live mining charge.
pub const CHARGE: Color = Color::rgb(255, 255, 255);
/// Loose rubble colour.
pub const RUBBLE: Color = Color::rgb(185, 150, 110);
/// Stranded miners.
pub const MINER: Color = Color::rgb(255, 235, 120);
/// The bedrock frame.
pub const FRAME: Color = Color::rgb(90, 90, 105);

/// Colour of a pad.
pub fn pad_color(kind: PadKind) -> Color {
    match kind {
        PadKind::Start => Color::rgb(120, 160, 255),
        PadKind::Fuel => Color::rgb(60, 220, 220),
        PadKind::Target => Color::rgb(255, 90, 220),
        PadKind::Rescue => Color::rgb(255, 200, 60),
    }
}

/// The world view size in dots for a terminal of `size` cells (row 0 is the HUD).
pub fn view_dots(size: Size) -> Size {
    Size::new(size.w * 2, size.h.saturating_sub(1) * 4)
}

/// `Render` system.
pub fn draw(w: &mut World) {
    let size = w.resource::<Viewport>().size;
    let alpha = w.resource::<Time>().alpha;
    let state = *w.resource::<State<GameState>>().get();
    let view = view_dots(size);
    let ship = w
        .query::<(&RigidBody, &Ship)>()
        .iter()
        .next()
        .map(|(b, s)| (*b, *s));
    if let Some((b, _)) = &ship {
        let (pos, _) = b.interpolated(alpha);
        let world = {
            let t = w.resource::<Terrain>();
            Size::new(t.width() as u16, t.height() as u16)
        };
        w.resource_mut::<Camera>().follow(pos, view, world);
    }
    let cam = *w.resource::<Camera>();
    let origin = Vec2::new(cam.x as f32, cam.y as f32);

    if w.get_resource::<Capabilities>().is_some_and(|c| c.pixels) {
        crate::pixels::draw_world(w, size, view, cam, ship, alpha);
        crate::lighting::draw(w, size, view, cam, ship, alpha);
        draw_hud(w, ship, size, origin, view);
        draw_overlay(w, state, size);
        return;
    }

    let mut canvas = BrailleCanvas::new(size.w, size.h.saturating_sub(1));
    {
        let t = w.resource::<Terrain>();
        let level = w.resource::<Level>();
        // a Braille cell shows one colour, and the last dot set picks it: draw rock first and
        // pads and bedrock after, so a 2-dot pad keeps its colour in a cell it shares with the
        // rock beneath it
        let mut on_top = Vec::new();
        for y in 0..i32::from(view.h) {
            for x in 0..i32::from(view.w) {
                let p = Point::new(cam.x + x, cam.y + y);
                match t.tile(p) {
                    termarc::physics::Tile::Empty => {}
                    termarc::physics::Tile::Rock => {
                        let cracked = level.plugs.iter().any(|plug| plug.contains(p));
                        canvas.set(Point::new(x, y), if cracked { CRACKED } else { ROCK });
                    }
                    termarc::physics::Tile::Bedrock => on_top.push((x, y, p)),
                }
            }
        }
        for (x, y, p) in on_top {
            let color = level.pad_at(p).map_or(FRAME, |pad| pad_color(pad.kind));
            canvas.set(Point::new(x, y), color);
        }
    }
    for (b, _) in w.query::<(&RigidBody, &crate::charges::Charge)>().iter() {
        let (pos, _) = b.interpolated(alpha);
        let p = (pos - origin).floor_point();
        for d in [
            Point::new(0, 0),
            Point::new(1, 0),
            Point::new(0, 1),
            Point::new(1, 1),
        ] {
            canvas.set(p + d, CHARGE);
        }
    }
    for (b, r) in w.query::<(&RigidBody, &Rubble)>().iter() {
        let (pos, angle) = b.interpolated(alpha);
        for tile in r.world_tiles(pos, angle) {
            canvas.set((tile - origin).floor_point(), RUBBLE);
        }
    }
    w.resource::<Particles>()
        .draw_braille(&mut canvas, alpha, origin);
    // miners: a 3-dot-tall figure; waving while waiting, legs moving while walking
    let blink = (w.resource::<Time>().elapsed.as_millis() / 300).is_multiple_of(2);
    {
        let level = w.resource::<Level>();
        for m in w.query::<&Miner>().iter() {
            let top = level.pads[m.pad].top as f32;
            let feet = (Vec2::new(m.x, top - 1.0) - origin).floor_point();
            let c = MINER;
            canvas.set(feet + Point::new(0, -2), c); // head
            canvas.set(feet + Point::new(0, -1), c); // body
            let (arm, legs) = if m.walking {
                (-1, if blink { [-1, 1] } else { [0, 0] })
            } else {
                (if blink { -2 } else { -1 }, [-1, 1])
            };
            canvas.set(feet + Point::new(1, arm), c);
            canvas.set(feet + Point::new(legs[0], 0), c);
            canvas.set(feet + Point::new(legs[1], 0), c);
        }
    }
    if let Some((b, s)) = &ship {
        let (pos, angle) = b.interpolated(alpha);
        let color = if s.fuel < 20.0 {
            Color::YELLOW
        } else {
            Color::WHITE
        };
        let pts: Vec<Point> = OUTLINE
            .iter()
            .map(|v| (pos + v.rotate(angle) - origin).round_point())
            .collect();
        for i in 0..pts.len() {
            canvas.line(pts[i], pts[(i + 1) % pts.len()], color);
        }
    }

    let mut frame = w.resource_mut::<Frame>();
    canvas.draw(&mut frame.layer(0), Point::new(0, 1));
    drop(frame);
    crate::lighting::draw(w, size, view, cam, ship, alpha);
    draw_hud(w, ship, size, origin, view);
    draw_overlay(w, state, size);
}

/// Lay out HUD items (priority, text, colour) left to right in `width` columns: two-space
/// gaps if everything fits, else one-space gaps, else drop the items with the highest priority
/// number until it fits. Returns each kept item's column.
pub fn hud_layout(items: &[(u8, String, Color)], width: i32) -> Vec<(i32, String, Color)> {
    let mut kept: Vec<&(u8, String, Color)> = items.iter().collect();
    loop {
        let text: i32 = kept
            .iter()
            .map(|(_, t, _)| widgets::str_width(t) as i32)
            .sum();
        let gaps = kept.len().saturating_sub(1) as i32;
        let gap = if 1 + text + 2 * gaps < width { 2 } else { 1 };
        if 1 + text + gap * gaps < width || kept.len() <= 1 {
            let mut x = 1;
            return kept
                .into_iter()
                .map(|(_, t, c)| {
                    let at = x;
                    x += widgets::str_width(t) as i32 + gap;
                    (at, t.clone(), *c)
                })
                .collect();
        }
        let worst = kept
            .iter()
            .enumerate()
            .max_by_key(|(_, (p, _, _))| *p)
            .map(|(i, _)| i)
            .expect("more than one item");
        kept.remove(worst);
    }
}

fn draw_hud(w: &World, ship: Option<(RigidBody, Ship)>, size: Size, origin: Vec2, view: Size) {
    let session = *w.resource::<Session>();
    let level = w.resource::<Level>();
    let mut frame = w.resource_mut::<Frame>();
    let mut l = frame.layer(5);
    let hud = Rect::new(0, 0, i32::from(size.w), 1);
    l.clear(hud, Style::DEFAULT.on(Color::rgb(20, 20, 28)));
    // items in display order, each with a priority: when the row is too narrow, the gaps
    // shrink, then the least important items go (the score always stays)
    let mut items: Vec<(u8, String, Color)> = Vec::new();
    let mut put = |_: &mut LayerMut<'_>, priority: u8, text: String, color: Color| {
        items.push((priority, text, color));
    };
    if let Some((b, s)) = ship {
        let fuel = s.fuel.round() as i32;
        let bar: String = (0..8)
            .map(|i| if i * 25 < fuel * 2 { '█' } else { '░' })
            .collect();
        let fuel_color = if fuel < 20 {
            Color::RED
        } else {
            Color::rgb(60, 220, 220)
        };
        put(&mut l, 1, format!("FUEL {bar} {fuel:3}"), fuel_color);
        let speed = b.vel.length();
        let speed_color = if speed < tuning::CRASH_SPEED * 0.8 {
            Color::GREEN
        } else if speed < tuning::CRASH_SPEED {
            Color::YELLOW
        } else {
            Color::RED
        };
        put(&mut l, 2, format!("SPD {speed:4.1}"), speed_color);
        let tilt = b.heading().to_degrees();
        let tilt_color = if tilt.abs() < tuning::LAND_TILT.to_degrees() {
            Color::GREEN
        } else {
            Color::YELLOW
        };
        put(&mut l, 5, format!("TILT {tilt:+3.0}°"), tilt_color);
    }
    if let Some((_, s)) = ship {
        let rack: String = (0..crate::charges::MAX_CHARGES)
            .map(|i| if i < s.charges { '◆' } else { '◇' })
            .collect();
        put(&mut l, 6, rack, CRACKED);
    }
    let rescue = *w.resource::<Rescue>();
    let aboard = ship.map_or(0, |(_, s)| s.passengers);
    put(
        &mut l,
        3,
        format!("MINERS {}/{}▲{aboard}", rescue.rescued, rescue.total),
        MINER,
    );
    put(&mut l, 4, "♥".repeat(session.lives as usize), Color::RED);
    put(&mut l, 7, format!("C{}", level.number), Color::GREY);
    put(&mut l, 0, format!("SCORE {}", session.score), Color::WHITE);
    for (x, text, color) in hud_layout(&items, i32::from(size.w)) {
        l.text(
            Point::new(x, 0),
            text,
            Style::fg(color).on(Color::rgb(20, 20, 28)),
        );
    }

    let toast = w.resource::<Toast>();
    if toast.timer > 0.0 {
        widgets::centered_text(
            &mut l,
            Rect::new(0, 1, i32::from(size.w), 1),
            &toast.text,
            Style::fg(MINER).with(Attrs::BOLD),
        );
    }

    // point to the nearest waiting miner while there are free seats, otherwise to base
    let from = ship.map_or(origin, |(b, _)| b.pos);
    let waiting = if aboard < CAPACITY {
        w.query::<&Miner>()
            .iter()
            .map(|m| level.pads[m.pad])
            .min_by(|a, b| {
                let da = Vec2::from(a.approach()).distance(from);
                let db = Vec2::from(b.approach()).distance(from);
                da.total_cmp(&db)
            })
    } else {
        None
    };
    let goal = waiting.unwrap_or(*level.pad(PadKind::Target));
    let target = goal.approach();
    let rel = Vec2::from(target) - origin;
    let (vw, vh) = (f32::from(view.w), f32::from(view.h));
    if rel.x < 0.0 || rel.y < 0.0 || rel.x >= vw || rel.y >= vh {
        let centre = Vec2::new(vw / 2.0, vh / 2.0);
        let d = rel - centre;
        let arrows = ['→', '↘', '↓', '↙', '←', '↖', '↑', '↗'];
        let octant = ((d.angle() / std::f32::consts::FRAC_PI_4).round() as i32).rem_euclid(8);
        // walk from the centre toward the target until hitting the view edge
        let scale = (centre.x / d.x.abs().max(1e-3)).min(centre.y / d.y.abs().max(1e-3));
        let edge = centre + d * (scale * 0.97);
        let cell = Point::new((edge.x / 2.0) as i32, (edge.y / 4.0) as i32 + 1);
        l.text(
            cell,
            arrows[octant as usize].to_string(),
            Style::fg(pad_color(goal.kind)).with(Attrs::BOLD),
        );
    }
}

/// `label ........ points`, fixed width so the tally lines up.
fn tally_line(label: &str, points: u64) -> String {
    let points = points.to_string();
    let dots = 34usize.saturating_sub(widgets::str_width(label) + points.len() + 2);
    format!("{label} {} {points}", ".".repeat(dots))
}

/// `m:ss`.
fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The high-score table, the run that just ended highlighted.
fn score_table(scores: &HighScores) -> Vec<(String, Color)> {
    if scores.entries.is_empty() {
        return Vec::new();
    }
    let mut v = vec![("HIGH SCORES".to_string(), Color::rgb(255, 180, 60))];
    for (i, e) in scores.entries.iter().enumerate() {
        let mark = if scores.last == Some(i) { '▶' } else { ' ' };
        v.push((
            format!(
                "{mark} {}. {:>7}  cave {:<2}  seed {}",
                i + 1,
                e.score,
                e.cave,
                e.seed
            ),
            if scores.last == Some(i) {
                Color::GREEN
            } else {
                Color::WHITE
            },
        ));
    }
    v
}

fn draw_overlay(w: &World, state: GameState, size: Size) {
    let session = *w.resource::<Session>();
    let level_no = w.resource::<Level>().number;
    let screen = Rect::new(0, 0, i32::from(size.w), i32::from(size.h));
    let lines: Vec<(String, Color)> = match state {
        GameState::Playing => return,
        GameState::Title => vec![
            ("C A V E F A L L".into(), Color::rgb(255, 180, 60)),
            (String::new(), Color::WHITE),
            (
                "Rescue the miners stranded on yellow pads".into(),
                Color::WHITE,
            ),
            ("and bring them to the magenta base.".into(), Color::WHITE),
            (
                "Refuel on cyan pads. Land slowly and upright.".into(),
                Color::WHITE,
            ),
            (String::new(), Color::WHITE),
            (
                "w/↑ thrust   a d / ← → rotate   f fire charge".into(),
                Color::GREY,
            ),
            ("Blast through cracked red rock.".into(), Color::WHITE),
            ("space latch engine   p / Esc pause".into(), Color::GREY),
            (String::new(), Color::WHITE),
            ("Enter: launch    q: quit".into(), Color::YELLOW),
            (
                {
                    let best = w.resource::<HighScores>().best();
                    if best > 0 {
                        format!("best {best}")
                    } else {
                        String::new()
                    }
                },
                Color::GREY,
            ),
        ],
        GameState::Paused => vec![
            ("PAUSED".into(), Color::YELLOW),
            (String::new(), Color::WHITE),
            ("p / Enter: resume    q: quit to title".into(), Color::GREY),
        ],
        GameState::Crashed => {
            let (cause, speed) = session
                .last_crash
                .unwrap_or((crate::ship::CrashCause::HullImpact, 0.0));
            let mut v = vec![
                ("SHIP LOST".into(), Color::RED),
                (cause.describe().to_string(), Color::WHITE),
            ];
            if speed > 0.0 {
                v.push((format!("impact at {speed:.0} dots/s"), Color::GREY));
            }
            let left = session.lives.saturating_sub(1);
            v.push((
                if left > 0 {
                    format!("{left} ship(s) left")
                } else {
                    "no ships left".into()
                },
                Color::GREY,
            ));
            v
        }
        GameState::LevelComplete => vec![
            (format!("CAVE {level_no} CLEARED"), Color::GREEN),
            (
                {
                    let r = w.resource::<Rescue>();
                    if r.lost > 0 {
                        format!("miners rescued {}/{} ({} lost)", r.rescued, r.total, r.lost)
                    } else {
                        format!("miners rescued {}/{}", r.rescued, r.total)
                    }
                },
                MINER,
            ),
            (String::new(), Color::WHITE),
            (tally_line("landing", session.tally.landing), Color::WHITE),
            (tally_line("fuel left", session.tally.fuel), Color::WHITE),
            (
                tally_line(
                    &format!(
                        "time {} (par {})",
                        clock(session.tally.seconds),
                        clock(session.tally.par)
                    ),
                    session.tally.time,
                ),
                Color::WHITE,
            ),
            (
                tally_line("nobody lost", session.tally.perfect),
                Color::WHITE,
            ),
            (tally_line("score", session.score), Color::rgb(255, 180, 60)),
            (String::new(), Color::WHITE),
            (format!("Enter: on to cave {}", level_no + 1), Color::YELLOW),
        ],
        GameState::GameOver => {
            let scores = w.resource::<HighScores>();
            let mut v = vec![
                ("GAME OVER".into(), Color::RED),
                (
                    format!("final score {}   reached cave {level_no}", session.score),
                    Color::WHITE,
                ),
            ];
            if let Some(rank) = scores.last {
                v.push((
                    if rank == 0 {
                        "a new high score!".into()
                    } else {
                        format!("#{} in the high scores", rank + 1)
                    },
                    Color::GREEN,
                ));
            }
            v.push((String::new(), Color::WHITE));
            v.extend(score_table(&scores));
            if let Some(e) = &scores.error {
                v.push((format!("(scores not saved: {e})"), Color::RED));
            }
            v.push((String::new(), Color::WHITE));
            v.push(("Enter: title".into(), Color::YELLOW));
            v
        }
    };
    let width = lines
        .iter()
        .map(|(t, _)| widgets::str_width(t))
        .max()
        .unwrap_or(0) as i32
        + 6;
    let height = lines.len() as i32 + 2;
    let rect = Rect::new(
        (screen.w - width) / 2,
        (screen.h - height) / 2,
        width.min(screen.w),
        height.min(screen.h),
    );
    let mut frame = w.resource_mut::<Frame>();
    let mut l = frame.layer(10);
    let inner = widgets::panel(
        &mut l,
        rect,
        None,
        Style::fg(Color::GREY).on(Color::rgb(15, 15, 20)),
    );
    for (i, (text, color)) in lines.iter().enumerate() {
        widgets::centered_text(
            &mut l,
            inner.row(i as i32),
            text,
            Style::fg(*color).on(Color::rgb(15, 15, 20)),
        );
    }
}
