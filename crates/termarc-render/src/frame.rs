use crate::pixels::{Image, ImageRect, PixelSpace, Points, Sampling, Shape};
use crate::{BorderStyle, Camera, Style};
use termarc_core::{Color, Glyph, Point, Rect, Size, Vec2};
use termarc_light::LightScene;
use termarc_mesh::Scene3D;
use termarc_raycast::GridView;

/// A single backend-agnostic drawing instruction, in layer-local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCmd {
    /// Put one glyph.
    Glyph {
        /// Cell.
        pos: Point,
        /// What to draw.
        glyph: Glyph,
    },
    /// A single line of text starting at `pos` (no wrapping; newlines are not interpreted).
    Text {
        /// Start cell.
        pos: Point,
        /// The text.
        text: String,
        /// Style.
        style: Style,
        /// Truncate after this many columns.
        max_width: Option<u16>,
    },
    /// Fill a rectangle with one glyph.
    Fill {
        /// Area.
        rect: Rect,
        /// Glyph.
        glyph: Glyph,
    },
    /// Recolor the cells in `rect` without changing their characters (highlights, tints).
    Tint {
        /// Area.
        rect: Rect,
        /// New foreground, if any.
        fg: Option<Color>,
        /// New background, if any.
        bg: Option<Color>,
    },
    /// Draw a border around `rect` (the border occupies the outermost cells).
    Border {
        /// Area including the border.
        rect: Rect,
        /// Character set.
        border: BorderStyle,
        /// Border style.
        style: Style,
        /// Optional title written into the top edge.
        title: Option<String>,
    },
    /// A vector shape in the layer's pixel units (see [`PixelSpace`]).
    Shape {
        /// The shape.
        shape: Shape,
        /// Its colour.
        color: Color,
        /// Opacity, 0 (invisible) to 255 (opaque).
        alpha: u8,
    },
    /// A batch of dots (particles) in the layer's pixel units.
    Points(Points),
    /// An image drawn into `dest` (layer pixel units).
    Image {
        /// The image (shared; backends upload only what changed).
        image: Image,
        /// The image's version when this command was recorded, so a frame keeps meaning
        /// what was drawn even if the shared image is edited afterwards.
        version: u64,
        /// Where to draw it: top-left and size, in layer units.
        dest: (Vec2, Vec2),
        /// Which part of the image, in its pixels (`None` = all of it).
        src: Option<ImageRect>,
        /// Filtering when scaled.
        sampling: Sampling,
    },
    /// Light everything drawn beneath this command (within the layer's clip) with a
    /// ray-traced light scene. Positions are in the layer's pixel units, one occluder cell
    /// per unit.
    Light(LightScene),
    /// A 3D view of a grid world filling `dest` (top-left and size, in layer units). With
    /// real pixels it's cast per pixel; in a terminal, per half-block.
    GridView {
        /// What to show.
        view: Box<GridView>,
        /// The world's version when recorded (frames keep meaning what was drawn).
        world_version: u64,
        /// The textures' version when recorded.
        textures_version: u64,
        /// Where, in layer units.
        dest: (Vec2, Vec2),
    },
    /// A 3D scene of triangle meshes filling `dest` (top-left and size, in layer units).
    /// With real pixels it's rasterized on the GPU; in a terminal, on the CPU per half-block.
    Scene3D {
        /// What to show.
        scene: Box<Scene3D>,
        /// Where, in layer units.
        dest: (Vec2, Vec2),
    },
}

impl DrawCmd {
    /// Whether this is a pixel command (shape, points, image) rather than a cell command.
    pub fn is_pixels(&self) -> bool {
        matches!(
            self,
            DrawCmd::Shape { .. }
                | DrawCmd::Points(_)
                | DrawCmd::Image { .. }
                | DrawCmd::Light(_)
                | DrawCmd::GridView { .. }
                | DrawCmd::Scene3D { .. }
        )
    }
}

/// A z-ordered list of commands with an optional clip rect and a translation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    /// Draw order: higher is on top. Equal z keeps insertion order.
    pub z: i16,
    /// Screen-space clip (`None` = whole frame).
    pub clip: Option<Rect>,
    /// Added to every command position (layer-local → screen).
    pub offset: Point,
    /// How pixel commands' units map to cells (after `offset`), and their cell fallback.
    pub space: PixelSpace,
    /// The commands.
    pub cmds: Vec<DrawCmd>,
}

impl Layer {
    /// This layer's settings (z, clip, offset, pixel space) with no commands.
    pub fn clone_settings(&self) -> Layer {
        Layer {
            z: self.z,
            clip: self.clip,
            offset: self.offset,
            space: self.space,
            cmds: Vec::new(),
        }
    }
}

/// Everything to be drawn this frame. Filled by game systems, consumed by a backend.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    size: Size,
    layers: Vec<Layer>,
}

impl Frame {
    /// An empty frame of the given size.
    pub fn new(size: Size) -> Self {
        Frame {
            size,
            layers: Vec::new(),
        }
    }
    /// Frame size in cells.
    pub fn size(&self) -> Size {
        self.size
    }
    /// The whole-frame rect.
    pub fn area(&self) -> Rect {
        self.size.rect()
    }
    /// Change the size (e.g. after a resize) and drop all layers.
    pub fn reset(&mut self, size: Size) {
        self.size = size;
        self.layers.clear();
    }
    /// Drop all layers, keeping the size.
    pub fn clear(&mut self) {
        self.layers.clear();
    }
    /// Layers in insertion order.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }
    /// Whether nothing has been drawn.
    pub fn is_empty(&self) -> bool {
        self.layers.iter().all(|l| l.cmds.is_empty())
    }

    /// Start a new screen-space layer at depth `z`.
    pub fn layer(&mut self, z: i16) -> LayerMut<'_> {
        self.push_layer(Layer {
            z,
            ..Layer::default()
        })
    }

    /// Start a new layer at depth `z` clipped to `clip` (screen space, no translation).
    pub fn layer_clipped(&mut self, z: i16, clip: Rect) -> LayerMut<'_> {
        self.push_layer(Layer {
            z,
            clip: Some(clip),
            ..Layer::default()
        })
    }

    /// Start a world-space layer: positions are world coordinates, transformed by `camera`
    /// and clipped to its viewport.
    pub fn layer_with_camera(&mut self, z: i16, camera: &Camera) -> LayerMut<'_> {
        self.push_layer(Layer {
            z,
            clip: Some(camera.viewport),
            offset: camera.offset(),
            ..Layer::default()
        })
    }

    #[cfg(test)]
    pub(crate) fn layers_mut_for_test(&mut self) -> &mut Vec<Layer> {
        &mut self.layers
    }

    /// Add a fully specified layer (z, clip, offset, pixel space, commands).
    pub fn add_layer(&mut self, layer: Layer) -> LayerMut<'_> {
        self.push_layer(layer)
    }

    /// The most recently added layer, to keep adding to it.
    pub fn last_layer(&mut self) -> Option<LayerMut<'_>> {
        self.layers.last_mut().map(|layer| LayerMut { layer })
    }

    fn push_layer(&mut self, layer: Layer) -> LayerMut<'_> {
        self.layers.push(layer);
        LayerMut {
            layer: self.layers.last_mut().expect("just pushed"),
        }
    }
}

/// Builder for one layer's commands.
pub struct LayerMut<'f> {
    layer: &'f mut Layer,
}

impl LayerMut<'_> {
    /// Push a raw command.
    pub fn push(&mut self, cmd: DrawCmd) -> &mut Self {
        self.layer.cmds.push(cmd);
        self
    }
    /// The layer's clip rect, if any (screen space).
    pub fn clip(&self) -> Option<Rect> {
        self.layer.clip
    }
    /// Set how this layer's pixel units map to cells (see [`PixelSpace`]).
    pub fn pixel_space(&mut self, space: PixelSpace) -> &mut Self {
        self.layer.space = space;
        self
    }
    /// Draw a shape (opaque).
    pub fn shape(&mut self, shape: Shape, color: Color) -> &mut Self {
        self.push(DrawCmd::Shape {
            shape,
            color,
            alpha: 255,
        })
    }
    /// Draw a shape with opacity `alpha` (0–255).
    pub fn shape_alpha(&mut self, shape: Shape, color: Color, alpha: u8) -> &mut Self {
        self.push(DrawCmd::Shape {
            shape,
            color,
            alpha,
        })
    }
    /// A 3D view filling `size` layer units from `pos` (see [`DrawCmd::GridView`]).
    pub fn grid_view(&mut self, view: GridView, pos: Vec2, size: Vec2) -> &mut Self {
        self.push(DrawCmd::GridView {
            world_version: view.world.version(),
            textures_version: view.textures.version(),
            view: Box::new(view),
            dest: (pos, size),
        })
    }
    /// A 3D mesh scene filling `size` layer units from `pos` (see [`DrawCmd::Scene3D`]).
    pub fn scene3d(&mut self, scene: Scene3D, pos: Vec2, size: Vec2) -> &mut Self {
        self.push(DrawCmd::Scene3D {
            scene: Box::new(scene),
            dest: (pos, size),
        })
    }
    /// Light everything beneath (see [`DrawCmd::Light`]).
    pub fn light(&mut self, scene: LightScene) -> &mut Self {
        self.push(DrawCmd::Light(scene))
    }
    /// Draw a batch of dots.
    pub fn points(&mut self, points: Points) -> &mut Self {
        self.push(DrawCmd::Points(points))
    }
    /// Draw all of `image` with its top-left at `pos` and size `size` (layer units).
    pub fn image(&mut self, image: &Image, pos: Vec2, size: Vec2) -> &mut Self {
        self.push(DrawCmd::Image {
            image: image.clone(),
            version: image.version(),
            dest: (pos, size),
            src: None,
            sampling: Sampling::Nearest,
        })
    }
    /// Draw one glyph.
    pub fn glyph(&mut self, pos: Point, glyph: impl Into<Glyph>) -> &mut Self {
        self.push(DrawCmd::Glyph {
            pos,
            glyph: glyph.into(),
        })
    }
    /// Draw text.
    pub fn text(&mut self, pos: Point, text: impl Into<String>, style: Style) -> &mut Self {
        self.push(DrawCmd::Text {
            pos,
            text: text.into(),
            style,
            max_width: None,
        })
    }
    /// Draw text truncated to `max_width` columns.
    pub fn text_clipped(
        &mut self,
        pos: Point,
        text: impl Into<String>,
        style: Style,
        max_width: u16,
    ) -> &mut Self {
        self.push(DrawCmd::Text {
            pos,
            text: text.into(),
            style,
            max_width: Some(max_width),
        })
    }
    /// Fill a rect.
    pub fn fill(&mut self, rect: Rect, glyph: impl Into<Glyph>) -> &mut Self {
        self.push(DrawCmd::Fill {
            rect,
            glyph: glyph.into(),
        })
    }
    /// Recolor a rect, keeping its characters.
    pub fn tint(&mut self, rect: Rect, fg: Option<Color>, bg: Option<Color>) -> &mut Self {
        self.push(DrawCmd::Tint { rect, fg, bg })
    }
    /// Clear a rect to spaces with background `style.bg` (or the default background).
    pub fn clear(&mut self, rect: Rect, style: Style) -> &mut Self {
        let mut g = style.glyph(' ');
        g.bg = Some(style.bg.unwrap_or_default());
        self.fill(rect, g)
    }
    /// Draw a border, optionally titled.
    pub fn border(
        &mut self,
        rect: Rect,
        border: BorderStyle,
        style: Style,
        title: Option<&str>,
    ) -> &mut Self {
        self.push(DrawCmd::Border {
            rect,
            border,
            style,
            title: title.map(str::to_string),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_record_commands() {
        let mut f = Frame::new(Size::new(4, 4));
        assert!(f.is_empty());
        f.layer(3)
            .glyph(Point::new(0, 0), '@')
            .text(Point::ZERO, "x", Style::DEFAULT);
        f.layer_clipped(1, Rect::new(0, 0, 2, 2))
            .fill(Rect::new(0, 0, 4, 4), '.');
        assert_eq!(f.layers().len(), 2);
        assert_eq!(f.layers()[0].cmds.len(), 2);
        assert_eq!(f.layers()[1].clip, Some(Rect::new(0, 0, 2, 2)));
        f.reset(Size::new(8, 2));
        assert!(f.is_empty());
        assert_eq!(f.area(), Rect::new(0, 0, 8, 2));
    }
}
