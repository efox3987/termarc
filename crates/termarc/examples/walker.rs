//! Turn-based demo: walk around a generated cave with field of view. The app sleeps until
//! you press a key. Run: `cargo run -p termarc --example walker` (q or ctrl+c quits).
#![allow(missing_docs)]

use termarc::grid::mapgen::{self, Map};
use termarc::prelude::*;

struct Player(Point);
struct Seen(Grid<bool>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Act {
    Move(Dir),
    Quit,
}

fn main() -> termarc::Result<()> {
    let map = mapgen::cellular_automata(80, 40, 0.45, 4, &mut Rng::seed_from_u64(42));
    let actions = ActionMap::new()
        .with_all(
            keys::directions()
                .into_iter()
                .map(|(k, d)| (k, Act::Move(d))),
        )
        .with('q', Act::Quit);
    App::new()
        .with_backend(TerminalBackend::new()?)
        .loop_mode(LoopMode::Reactive { max_wait: None })
        .with_plugin(DefaultPlugins)
        .with_actions(actions)
        .with_resource(Player(map.start))
        .with_resource(Seen(Grid::new(80, 40, false)))
        .with_resource(map)
        .with_system(Stage::Update, |w: &mut World| {
            match w.resource::<ActionState<Act>>().first() {
                Some(Act::Quit) => w.send_event(AppExit),
                Some(Act::Move(d)) => {
                    let next = w.resource::<Player>().0 + d.offset();
                    if w.resource::<Map>().is_floor(next) {
                        w.resource_mut::<Player>().0 = next;
                    }
                }
                None => {}
            }
        })
        .with_system(Stage::Render, |w: &mut World| {
            let map = w.resource::<Map>();
            let player = w.resource::<Player>().0;
            let mut seen = w.resource_mut::<Seen>();
            let mut visible = Grid::new(80, 40, false);
            fov(
                player,
                12,
                |p| !map.is_floor(p),
                |p| {
                    visible.set(p, true);
                    seen.0.set(p, true);
                },
            );
            let size = w.resource::<Viewport>().size;
            let (view, status) = size.rect().split_top(size.h as i32 - 1);
            let mut cam = Camera::new(player, view);
            cam.follow_clamped(player, map.tiles.rect());
            let mut frame = w.resource_mut::<Frame>();
            {
                let mut l = frame.layer_with_camera(0, &cam);
                for (p, _) in map.tiles.iter() {
                    let (lit, mem) = (visible.get(p) == Some(&true), seen.0[p]);
                    if !lit && !mem {
                        continue;
                    }
                    let (ch, c) = if map.is_floor(p) {
                        ('.', Color::rgb(130, 110, 80))
                    } else {
                        ('#', Color::rgb(160, 150, 140))
                    };
                    l.glyph(p, Glyph::new(ch).fg(if lit { c } else { c.scale(0.35) }));
                }
                l.glyph(player, Glyph::new('@').fg(Color::YELLOW).bold());
            }
            frame.layer(1).text(
                status.origin(),
                format!(
                    " ({},{})  hjklyubn/arrows to move, q to quit",
                    player.x, player.y
                ),
                Style::fg(Color::GREY),
            );
        })
        .run()
}
