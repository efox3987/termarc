//! A mesh scene in a terminal: half-blocks of the CPU raster.
#![allow(missing_docs)]

use termarc_core::{Color, Mat4, Size, Vec2, Vec3};
use termarc_render::mesh::{Camera3, Material, Scene3D, prims, raster};
use termarc_render::{CellBuffer, Frame, PixelFallback, PixelSpace};

#[test]
fn a_scene_becomes_half_blocks_of_the_cpu_raster() {
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(-4.0, 0.0, 1.0),
        fov_y: 1.2,
        ..Default::default()
    });
    s.add(
        &prims::cube(),
        Material::color(Color::RED),
        Mat4::translation(Vec3::new(0.0, 0.0, 1.0)),
    );
    s.add(
        &prims::plane(20.0, 1.0),
        Material::color(Color::rgb(80, 80, 80)),
        Mat4::IDENTITY,
    );
    let mut f = Frame::new(Size::new(20, 10));
    f.layer(0)
        .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
        .scene3d(s.clone(), Vec2::new(2.0, 1.0), Vec2::new(16.0, 8.0));
    let mut buf = CellBuffer::new(Size::new(20, 10));
    buf.render(&f);
    // inside the destination every cell is an upper half-block; outside, untouched
    let g = buf.get(termarc_core::Point::new(10, 5)).unwrap();
    assert_eq!(g.ch, '▀');
    assert_eq!(buf.get(termarc_core::Point::new(0, 0)).unwrap().ch, ' ');
    // and the colours are the raster's, quantised: the centre is the red cube
    let px = raster::render(&s, 16, 16);
    let top = px[(2 * 4) * 16 + 8];
    // (the face toward the camera is in shadow from the sun: ambient only, so dark red)
    let (r, gr, b) = g.fg.to_rgb().unwrap();
    assert!(
        top[0] > top[1] * 10.0 && r > gr * 3 && r > b * 3,
        "{top:?} {:?}",
        g.fg
    );
    let s8 = |l: f32| {
        let s = if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (((s * 31.0).round() / 31.0) * 255.0).round() as u8
    };
    assert_eq!(r, s8(top[0]), "the cell is the raster's pixel, quantised");
}
