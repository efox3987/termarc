//! Rendering systems. They only read the world and write draw commands into the `Frame`.

use crate::combat::effective_stats;
use crate::components::*;
use crate::items::backpack;
use crate::log::GameLog;
use crate::map::{DungeonMap, Tile, player, player_pos};
use crate::state::{GameState, InvMode};
use crate::{GameConfig, GameMeta, MAX_DEPTH, Targeting};
use termarc::prelude::*;
use termarc::render::ui;

/// Width of the right-hand status panel.
pub const PANEL_W: i32 = 26;
/// Height of the message log (including its border).
pub const LOG_H: i32 = 8;

const BG: Color = Color::rgb(12, 12, 16);
const TEXT: Color = Color::rgb(210, 210, 200);
const DIM: Color = Color::rgb(120, 120, 120);
const ACCENT: Color = Color::rgb(255, 200, 90);

/// Screen layout: (map view, status panel, message log).
pub fn layout(size: Size) -> (Rect, Rect, Rect) {
    let screen = size.rect();
    let (left, panel) = screen.split_left(screen.w - PANEL_W.min(screen.w / 2));
    let (view, log) = left.split_top(left.h - LOG_H.min(left.h / 2));
    (view, panel, log)
}

fn camera(world: &World) -> Camera {
    let (view, _, _) = layout(world.resource::<Viewport>().size);
    let mut cam = Camera::new(player_pos(world), view);
    cam.follow_clamped(player_pos(world), world.resource::<DungeonMap>().rect());
    cam
}

/// Draw the dungeon, the status panel and the message log.
pub fn draw_game(world: &mut World) {
    let size = world.resource::<Viewport>().size;
    let (view, panel, log_area) = layout(size);
    let cam = camera(world);
    let map = world.resource::<DungeonMap>();
    let mut frame = world.resource_mut::<Frame>();
    frame.layer(-1).clear(size.rect(), Style::DEFAULT.on(BG));
    {
        let mut l = frame.layer_with_camera(0, &cam);
        for p in cam.visible_world_rect().intersect(&map.rect()).points() {
            let (visible, seen) = (map.is_visible(p), map.revealed[p]);
            if !visible && !seen {
                continue;
            }
            let (ch, fg, bg) = match map.tiles[p] {
                Tile::Wall => ('#', Color::rgb(150, 135, 110), Color::rgb(40, 34, 28)),
                Tile::Floor => ('.', Color::rgb(100, 95, 80), BG),
                Tile::Stairs => ('>', Color::rgb(255, 255, 140), BG),
            };
            let g = if visible {
                Glyph::new(ch).fg(fg).bg(bg)
            } else {
                Glyph::new(ch)
                    .fg(fg.desaturate().scale(0.45))
                    .bg(bg.desaturate().scale(0.6))
            };
            l.glyph(p, g);
        }
    }
    {
        let mut shown: Vec<(u8, Point, Glyph)> = world
            .query::<(&Position, &Renderable)>()
            .iter()
            .filter(|(p, _)| map.is_visible(p.0))
            .map(|(p, r)| (r.order, p.0, r.glyph))
            .collect();
        shown.sort_by_key(|(o, p, _)| (*o, p.y, p.x));
        let mut l = frame.layer_with_camera(1, &cam);
        for (_, p, g) in shown {
            l.glyph(p, g);
        }
    }
    drop(map);
    drop(frame);
    crate::lighting::draw(world, &cam);
    let mut frame = world.resource_mut::<Frame>();
    {
        let mut l = frame.layer(5);
        draw_panel(world, &mut l, panel);
        let inner = ui::panel(&mut l, log_area, Some("Messages"), Style::fg(DIM).on(BG));
        ui::message_log(&mut l, inner, &world.resource::<GameLog>().lines);
    }
    let _ = view;
}

fn draw_panel(world: &World, l: &mut LayerMut<'_>, area: Rect) {
    let inner = ui::panel(l, area, Some("Delve"), Style::fg(ACCENT).on(BG));
    let pl = player(world);
    let stats = *world.get::<Stats>(pl).expect("stats");
    let xp = *world.get::<Experience>(pl).expect("xp");
    let (power, defense) = effective_stats(world, pl).expect("stats");
    let meta = *world.resource::<GameMeta>();
    let mut y = inner.y;
    let line = |l: &mut LayerMut<'_>, y: &mut i32, text: String, style: Style| {
        l.text_clipped(Point::new(inner.x, *y), text, style, inner.w as u16);
        *y += 1;
    };
    line(
        l,
        &mut y,
        format!("Depth {}/{}   Turn {}", meta.depth, MAX_DEPTH, meta.turns),
        Style::fg(TEXT),
    );
    y += 1;
    ui::progress_bar(
        l,
        Rect::new(inner.x, y, inner.w, 1),
        stats.hp,
        stats.max_hp,
        Color::rgb(170, 30, 30),
        Color::rgb(60, 20, 20),
        "HP",
    );
    y += 1;
    ui::progress_bar(
        l,
        Rect::new(inner.x, y, inner.w, 1),
        xp.xp,
        xp.to_next(),
        Color::rgb(40, 90, 170),
        Color::rgb(20, 30, 60),
        "XP",
    );
    y += 2;
    line(l, &mut y, format!("Level   {}", xp.level), Style::fg(TEXT));
    line(l, &mut y, format!("Power   {power}"), Style::fg(TEXT));
    line(l, &mut y, format!("Defense {defense}"), Style::fg(TEXT));
    y += 1;
    let equipped: Vec<(Slot, String)> = world
        .query::<(&Equippable, &Name)>()
        .with::<Equipped>()
        .iter()
        .map(|(e, n)| (e.slot, n.0.clone()))
        .collect();
    for slot in [Slot::Weapon, Slot::Armor] {
        let name = equipped
            .iter()
            .find(|(s, _)| *s == slot)
            .map_or("-".to_string(), |(_, n)| n.clone());
        line(
            l,
            &mut y,
            format!("{:<7} {name}", format!("{slot:?}")),
            Style::fg(DIM),
        );
    }
    y += 1;
    line(l, &mut y, "In view:".into(), Style::fg(ACCENT));
    let map = world.resource::<DungeonMap>();
    let mut seen: Vec<(Point, Glyph, String, Stats)> = world
        .query::<(&Position, &Renderable, &Name, &Stats)>()
        .with::<Monster>()
        .iter()
        .filter(|(p, ..)| map.is_visible(p.0))
        .map(|(p, r, n, s)| (p.0, r.glyph, n.0.clone(), *s))
        .collect();
    let me = player_pos(world);
    seen.sort_by_key(|(p, ..)| (p.distance_sq(me), p.y, p.x));
    for (_, g, name, s) in seen.into_iter().take((inner.bottom() - y).max(0) as usize) {
        l.glyph(Point::new(inner.x, y), g);
        l.text_clipped(
            Point::new(inner.x + 2, y),
            format!("{name} {}/{}", s.hp, s.max_hp),
            Style::fg(TEXT),
            (inner.w - 2) as u16,
        );
        y += 1;
    }
}

/// The inventory overlay.
pub fn draw_inventory(world: &mut World) {
    let GameState::Inventory(mode) = *world.resource::<State<GameState>>().get() else {
        return;
    };
    let size = world.resource::<Viewport>().size;
    let pack = backpack(world);
    let items: Vec<Line> = pack
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let letter = (b'a' + i as u8) as char;
            let name = world
                .get::<Name>(*e)
                .map(|n| n.0.clone())
                .unwrap_or_default();
            let glyph = world
                .get::<Renderable>(*e)
                .map(|r| r.glyph)
                .unwrap_or_default();
            let mut line = Line::from(format!("{letter}) "))
                .push(Span::styled(glyph.ch.to_string(), Style::fg(glyph.fg)))
                .push(format!(" {name}"));
            if world.has::<Equipped>(*e) {
                line = line.push(Span::styled(" (equipped)", Style::fg(ACCENT)));
            }
            line
        })
        .collect();
    let title = match mode {
        InvMode::Use => "Use which item? (Esc to close)",
        InvMode::Drop => "Drop which item? (Esc to close)",
    };
    let w = 40.min(size.w as i32);
    let h = (items.len() as i32 + 2).min(size.h as i32);
    let area = size.rect().centered(w, h);
    let mut frame = world.resource_mut::<Frame>();
    let mut l = frame.layer(20);
    let inner = ui::panel(
        &mut l,
        area,
        Some(title),
        Style::fg(TEXT).on(Color::rgb(25, 25, 35)),
    );
    ui::list_select(&mut l, inner, &items, None, Style::DEFAULT);
}

/// The targeting cursor and blast radius.
pub fn draw_targeting(world: &mut World) {
    let Some(t) = world.get_resource::<Targeting>().map(|t| *t) else {
        return;
    };
    let cam = camera(world);
    let valid = crate::items::valid_target(world, &t);
    let mut frame = world.resource_mut::<Frame>();
    let mut l = frame.layer_with_camera(10, &cam);
    let area_color = if valid {
        Color::rgb(120, 60, 20)
    } else {
        Color::rgb(70, 70, 70)
    };
    for p in Rect::new(
        t.cursor.x - t.radius,
        t.cursor.y - t.radius,
        2 * t.radius + 1,
        2 * t.radius + 1,
    )
    .points()
    {
        if p.distance_sq(t.cursor) <= i64::from(t.radius * t.radius) {
            l.tint(Rect::new(p.x, p.y, 1, 1), None, Some(area_color));
        }
    }
    let cursor_bg = if valid {
        Color::rgb(230, 120, 40)
    } else {
        Color::rgb(140, 40, 40)
    };
    l.tint(
        Rect::new(t.cursor.x, t.cursor.y, 1, 1),
        Some(Color::WHITE),
        Some(cursor_bg),
    );
}

/// Help overlay.
pub fn draw_help(world: &mut World) {
    let size = world.resource::<Viewport>().size;
    let lines = [
        "Move / attack   hjkl yubn, arrows, 1-9",
        "Wait            . or 5",
        "Pick up         g or ,",
        "Inventory       i      Drop  d",
        "Descend         >",
        "Target          move cursor, Enter/f, Esc",
        "Quit            Q (or ctrl+c)",
        "",
        "Find the Amulet of the Deep on depth 5.",
        "",
        "Press any key to continue.",
    ];
    let area = size.rect().centered(46, lines.len() as i32 + 2);
    let mut frame = world.resource_mut::<Frame>();
    let mut l = frame.layer(20);
    let inner = ui::panel(
        &mut l,
        area,
        Some("Help"),
        Style::fg(TEXT).on(Color::rgb(25, 25, 35)),
    );
    for (i, s) in lines.iter().enumerate() {
        l.text_clipped(
            Point::new(inner.x, inner.y + i as i32),
            *s,
            Style::fg(TEXT),
            inner.w as u16,
        );
    }
}

const TITLE: [&str; 5] = [
    "██████  ███████ ██      ██    ██ ███████",
    "██   ██ ██      ██      ██    ██ ██     ",
    "██   ██ █████   ██      ██    ██ █████  ",
    "██   ██ ██      ██       ██  ██  ██     ",
    "██████  ███████ ███████   ████   ███████",
];

/// Title screen.
pub fn draw_menu(world: &mut World) {
    let size = world.resource::<Viewport>().size;
    let cfg = world.resource::<GameConfig>();
    let next_seed = cfg.seed.wrapping_add(cfg.games);
    let mut frame = world.resource_mut::<Frame>();
    let mut l = frame.layer(0);
    l.clear(size.rect(), Style::DEFAULT.on(BG));
    let area = size.rect().centered(44, 14);
    for (i, row) in TITLE.iter().enumerate() {
        let t = i as f32 / (TITLE.len() - 1) as f32;
        let c = Color::rgb(255, 210, 90).lerp(Color::rgb(200, 80, 40), t);
        ui::centered_text(&mut l, area.row(i as i32), row, Style::fg(c));
    }
    ui::centered_text(&mut l, area.row(6), "a termarc roguelike", Style::fg(DIM));
    ui::centered_text(
        &mut l,
        area.row(9),
        "[n] New game     [q] Quit",
        Style::fg(TEXT),
    );
    ui::centered_text(
        &mut l,
        area.row(11),
        &format!("seed {next_seed}"),
        Style::fg(DIM),
    );
}

/// Death / victory overlay.
pub fn draw_end(world: &mut World) {
    let won = *world.resource::<State<GameState>>().get() == GameState::Victory;
    let size = world.resource::<Viewport>().size;
    let meta = *world.resource::<GameMeta>();
    let level = world
        .query::<&Experience>()
        .with::<Player>()
        .single()
        .map_or(1, |x| x.level);
    let (title, color, text) = if won {
        (
            "Victory!",
            ACCENT,
            format!("You escaped with the amulet after {} turns.", meta.turns),
        )
    } else {
        (
            "You died",
            Color::RED,
            format!(
                "Slain on depth {} at level {level} after {} turns.",
                meta.depth, meta.turns
            ),
        )
    };
    let area = size.rect().centered(52, 7);
    let mut frame = world.resource_mut::<Frame>();
    let mut l = frame.layer(30);
    let inner = ui::panel(
        &mut l,
        area,
        Some(title),
        Style::fg(color).on(Color::rgb(20, 10, 10)),
    );
    ui::centered_text(&mut l, inner.row(1), &text, Style::fg(TEXT));
    ui::centered_text(
        &mut l,
        inner.row(3),
        "Press Enter to return to the menu",
        Style::fg(DIM),
    );
}
