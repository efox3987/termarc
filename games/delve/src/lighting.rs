//! Optional torchlight (`--lighting`): the player carries a torch whose light the walls
//! shadow, stairs glow, and fireballs flash. Drawn over the field-of-view dimming (which it
//! doesn't replace); purely visual, never part of the game state.

use termarc::prelude::*;
use termarc::render::light::{Light, LightScene, Occluders};

use crate::map::{DungeonMap, Tile, player_pos};

/// Whether to light the dungeon (a resource; absent means off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lighting(pub bool);

/// A fireball that just went off (shown on the next frame drawn).
#[derive(Clone, Copy, Debug, Default)]
pub struct Flash(pub Option<Point>);

/// Walls as occluders, rebuilt when the level changes.
struct WallOccluders {
    depth: i32,
    occ: Occluders,
}

/// Note a fireball at `at`.
pub fn flash(w: &mut World, at: Point) {
    w.insert_resource(Flash(Some(at)));
}

fn occluders(w: &mut World) -> Occluders {
    let depth = w.resource::<DungeonMap>().depth;
    if let Some(o) = w.get_resource::<WallOccluders>()
        && o.depth == depth
    {
        return o.occ.clone();
    }
    let occ = {
        let map = w.resource::<DungeonMap>();
        let (mw, mh) = (map.tiles.width(), map.tiles.height());
        let occ = Occluders::new(mw as u32, mh as u32);
        occ.edit(|set| {
            for y in 0..mh {
                for x in 0..mw {
                    set(
                        x as u32,
                        y as u32,
                        map.tiles[Point::new(x, y)] == Tile::Wall,
                    );
                }
            }
        });
        occ
    };
    w.insert_resource(WallOccluders {
        depth,
        occ: occ.clone(),
    });
    occ
}

/// The light scene, in map cells.
pub fn scene(w: &mut World) -> LightScene {
    let occ = occluders(w);
    let mut s = LightScene::new(occ);
    s.ambient = Color::rgb(95, 95, 118);
    s.samples = 16;
    let centre = |p: Point| Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5);
    s.lights.push(
        Light::point(centre(player_pos(w)), 10.0)
            .color(Color::rgb(255, 196, 120))
            .intensity(1.25)
            .size(0.45),
    );
    {
        let map = w.resource::<DungeonMap>();
        let (mw, mh) = (map.tiles.width(), map.tiles.height());
        for y in 0..mh {
            for x in 0..mw {
                let p = Point::new(x, y);
                if map.tiles[p] == Tile::Stairs && map.revealed[p] {
                    s.lights.push(
                        Light::point(centre(p), 5.0)
                            .color(Color::rgb(150, 170, 255))
                            .intensity(0.9),
                    );
                }
            }
        }
    }
    if let Some(at) = w.get_resource::<Flash>().and_then(|f| f.0) {
        s.lights.push(
            Light::point(centre(at), 9.0)
                .color(Color::rgb(255, 140, 50))
                .intensity(2.2)
                .size(1.0),
        );
    }
    s
}

/// Light the map view (call after the map and entities are drawn).
pub fn draw(w: &mut World, cam: &Camera) {
    if !w.get_resource::<Lighting>().is_some_and(|l| l.0) {
        return;
    }
    let scene = scene(w);
    if let Some(mut f) = w.get_resource_mut::<Flash>() {
        f.0 = None;
    }
    let mut frame = w.resource_mut::<Frame>();
    frame
        .layer_with_camera(2, cam)
        .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
        .light(scene);
}
