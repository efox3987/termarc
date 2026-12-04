//! The world: a versioned heightfield grid, and a versioned set of textures.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Cell flag: the cell's ceiling is open sky (rays leaving upward see the fog colour).
pub const SKY: u8 = 1;

/// One grid cell: open space between `floor` and `ceil` (world units, z up). A cell whose
/// floor reaches its ceiling is solid. A door slides up into the ceiling: `closed` is how
/// much of the opening it fills (1 = shut, 0 = open), from the ceiling down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// Floor height.
    pub floor: f32,
    /// Ceiling height.
    pub ceil: f32,
    /// Fraction of the opening filled by a door (0 for none).
    pub closed: f32,
    /// Texture of the cell's wall faces (and its door).
    pub wall: u8,
    /// Floor texture.
    pub floor_tex: u8,
    /// Ceiling texture.
    pub ceil_tex: u8,
    /// Flags ([`SKY`]).
    pub flags: u8,
}

impl Cell {
    /// A solid block.
    pub const fn solid(wall: u8) -> Cell {
        Cell {
            floor: 0.0,
            ceil: 0.0,
            closed: 0.0,
            wall,
            floor_tex: 0,
            ceil_tex: 0,
            flags: 0,
        }
    }

    /// Open space from `floor` to `ceil`.
    pub const fn open(floor: f32, ceil: f32, wall: u8, floor_tex: u8, ceil_tex: u8) -> Cell {
        Cell {
            floor,
            ceil,
            closed: 0.0,
            wall,
            floor_tex,
            ceil_tex,
            flags: 0,
        }
    }

    /// The top of the open gap: the ceiling, lowered by a door (it rises into the ceiling,
    /// so a part-open door leaves a gap at the bottom).
    pub fn top(&self) -> f32 {
        let c = self.closed.clamp(0.0, 1.0);
        if c <= 0.0 {
            self.ceil
        } else {
            self.ceil - (self.ceil - self.floor).max(0.0) * c
        }
    }

    /// The bottom of the open gap: the floor.
    pub fn bottom(&self) -> f32 {
        self.floor
    }

    /// Whether nothing can pass through (solid, or a shut door).
    pub fn is_solid(&self) -> bool {
        self.floor >= self.top()
    }
}

/// What changed in a grid since a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Nothing.
    None,
    /// Rows `start..end` (inclusive start, exclusive end).
    Rows(u32, u32),
    /// Possibly everything.
    All,
}

/// The cells of a world.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldData {
    width: u32,
    height: u32,
    cells: Vec<Cell>,
    version: u64,
    log: Vec<(u64, u32, u32)>,
}

impl WorldData {
    /// Width in cells.
    pub fn width(&self) -> u32 {
        self.width
    }
    /// Height in cells.
    pub fn height(&self) -> u32 {
        self.height
    }
    /// All cells, row-major.
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }
    /// The cell at (x, y), or `None` outside the grid (which is solid).
    pub fn get(&self, x: i32, y: i32) -> Option<&Cell> {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return None;
        }
        Some(&self.cells[(y as u32 * self.width + x as u32) as usize])
    }
    /// The version.
    pub fn version(&self) -> u64 {
        self.version
    }
}

struct WorldInner {
    id: u64,
    data: RwLock<WorldData>,
}

/// A shared, versioned heightfield world. Clones share it; edits bump the version and log
/// the rows they touched, so renderers re-upload only those.
#[derive(Clone)]
pub struct GridWorld(Arc<WorldInner>);

impl std::fmt::Debug for GridWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h, v) = self.read(|d| (d.width, d.height, d.version));
        write!(f, "GridWorld(#{} {w}x{h} v{v})", self.0.id)
    }
}

impl PartialEq for GridWorld {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
const LOG_LEN: usize = 32;

impl GridWorld {
    /// A `width`×`height` world filled with `fill`.
    pub fn new(width: u32, height: u32, fill: Cell) -> GridWorld {
        GridWorld(Arc::new(WorldInner {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            data: RwLock::new(WorldData {
                width,
                height,
                cells: vec![fill; (width * height) as usize],
                version: 1,
                log: Vec::new(),
            }),
        }))
    }
    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.0.id
    }
    /// (width, height).
    pub fn size(&self) -> (u32, u32) {
        self.read(|d| (d.width, d.height))
    }
    /// The current version.
    pub fn version(&self) -> u64 {
        self.read(|d| d.version)
    }
    /// Read the world.
    pub fn read<R>(&self, f: impl FnOnce(&WorldData) -> R) -> R {
        f(&self.0.data.read().unwrap_or_else(|e| e.into_inner()))
    }
    /// The cell at (x, y) (`None` outside).
    pub fn cell(&self, x: i32, y: i32) -> Option<Cell> {
        self.read(|d| d.get(x, y).copied())
    }
    /// Change cells: `f` gets a setter, and its changes become one new version (none if
    /// nothing changed).
    pub fn edit<R>(&self, f: impl FnOnce(&mut dyn FnMut(u32, u32, Cell)) -> R) -> R {
        let mut d = self.0.data.write().unwrap_or_else(|e| e.into_inner());
        let mut rows: Option<(u32, u32)> = None;
        let r = {
            let d = &mut *d;
            let mut set = |x: u32, y: u32, c: Cell| {
                if x >= d.width || y >= d.height {
                    return;
                }
                let i = (y * d.width + x) as usize;
                if d.cells[i] != c {
                    d.cells[i] = c;
                    rows = Some(rows.map_or((y, y + 1), |(a, b)| (a.min(y), b.max(y + 1))));
                }
            };
            f(&mut set)
        };
        if let Some((a, b)) = rows {
            d.version += 1;
            let v = d.version;
            d.log.push((v, a, b));
            if d.log.len() > LOG_LEN {
                d.log.remove(0);
            }
        }
        r
    }
    /// Set one cell.
    pub fn set(&self, x: u32, y: u32, c: Cell) {
        self.edit(|s| s(x, y, c));
    }
    /// What changed after `version` (0 = never seen).
    pub fn changes_since(&self, version: u64) -> Change {
        self.read(|d| {
            if version >= d.version {
                return Change::None;
            }
            if version == 0 || d.log.first().is_none_or(|(v, _, _)| *v > version + 1) {
                return Change::All;
            }
            let mut u: Option<(u32, u32)> = None;
            for &(v, a, b) in &d.log {
                if v > version {
                    u = Some(u.map_or((a, b), |(x, y)| (x.min(a), y.max(b))));
                }
            }
            u.map_or(Change::None, |(a, b)| Change::Rows(a, b))
        })
    }
}

/// Side of every texture, in texels.
pub const TEX: u32 = 64;

/// A texture: `TEX`×`TEX` sRGB texels, row-major from the top. On walls, floors and ceilings
/// alpha marks glow (255 = lit normally, 0 = fully emissive); on sprites, alpha below 128 is
/// transparent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture(pub Vec<[u8; 4]>);

impl Texture {
    /// A texture of one colour.
    pub fn solid(c: [u8; 4]) -> Texture {
        Texture(vec![c; (TEX * TEX) as usize])
    }
    /// A texture from `f(x, y)`.
    pub fn from_fn(f: impl Fn(u32, u32) -> [u8; 4]) -> Texture {
        let mut t = Vec::with_capacity((TEX * TEX) as usize);
        for y in 0..TEX {
            for x in 0..TEX {
                t.push(f(x, y));
            }
        }
        Texture(t)
    }
    /// The texel at (x, y) (wrapped).
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.0[((y % TEX) * TEX + x % TEX) as usize]
    }
}

struct TexInner {
    id: u64,
    data: RwLock<(Vec<Texture>, u64)>,
}

/// A shared, versioned list of textures, indexed by the ids in cells and sprites.
#[derive(Clone)]
pub struct TextureSet(Arc<TexInner>);

impl std::fmt::Debug for TextureSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.read(<[Texture]>::len);
        write!(f, "TextureSet(#{} {n} v{})", self.0.id, self.version())
    }
}

impl PartialEq for TextureSet {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl TextureSet {
    /// A set of textures.
    pub fn new(textures: Vec<Texture>) -> TextureSet {
        TextureSet(Arc::new(TexInner {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            data: RwLock::new((textures, 1)),
        }))
    }
    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.0.id
    }
    /// The version (bumped by every [`TextureSet::replace`]).
    pub fn version(&self) -> u64 {
        self.0.data.read().unwrap_or_else(|e| e.into_inner()).1
    }
    /// Read the textures.
    pub fn read<R>(&self, f: impl FnOnce(&[Texture]) -> R) -> R {
        f(&self.0.data.read().unwrap_or_else(|e| e.into_inner()).0)
    }
    /// Replace all textures.
    pub fn replace(&self, textures: Vec<Texture>) {
        let mut d = self.0.data.write().unwrap_or_else(|e| e.into_inner());
        d.0 = textures;
        d.1 += 1;
    }
}
