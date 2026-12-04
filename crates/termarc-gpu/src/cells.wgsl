// The cell pass: one full-screen triangle; each pixel finds its cell in a storage buffer and
// blends the cell's glyph between its background and foreground colours.
//
// Cell layout (4 × u32): glyph code, fg (0xRRGGBB sRGB), bg (0xRRGGBB sRGB), flags.
// Glyph codes (see atlas.rs): bits 0-12 atlas x, 13-25 atlas y, 29 atlas, 30 colour,
// 31 procedural. Atlas texels are fetched with integer loads, so the CPU reference can
// reproduce them exactly.

struct Uniforms {
    // cell size in physical pixels
    cell: vec2<f32>,
    // top-left of the grid in the target, in pixels
    origin: vec2<f32>,
    // grid size in cells
    grid: vec2<u32>,
    // colour outside the grid (0xRRGGBB)
    margin: u32,
    // coverage curve exponent (TEXT_CONTRAST)
    contrast: f32,
    // 1: cells without a background are see-through (bands drawn over pixel graphics)
    transparent: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(2) var mask_atlas: texture_2d<f32>;
@group(0) @binding(3) var colour_atlas: texture_2d<f32>;

const FLAG_REVERSE: u32 = 1u;
const FLAG_DIM: u32 = 2u;
const FLAG_UNDERLINE: u32 = 4u;
const FLAG_WIDE_RIGHT: u32 = 16u;
const FLAG_NO_BG: u32 = 32u;

const GLYPH_ATLAS: u32 = 0x20000000u;
const GLYPH_COLOUR: u32 = 0x40000000u;
const GLYPH_PROCEDURAL: u32 = 0x80000000u;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // a triangle that covers the whole target
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn unpack(rgb: u32) -> vec3<f32> {
    let r = f32((rgb >> 16u) & 255u) / 255.0;
    let g = f32((rgb >> 8u) & 255u) / 255.0;
    let b = f32(rgb & 255u) / 255.0;
    return vec3<f32>(srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b));
}

fn underline(flags: u32, local: vec2<f32>) -> f32 {
    if (flags & FLAG_UNDERLINE) != 0u {
        let thick = max(1.0, floor(u.cell.y / 16.0));
        if local.y >= u.cell.y - thick * 2.0 && local.y < u.cell.y - thick {
            return 1.0;
        }
    }
    return 0.0;
}

// `c` over premultiplied `acc` with coverage `a`.
fn over(acc: vec4<f32>, c: vec3<f32>, a: f32) -> vec4<f32> {
    return vec4<f32>(c * a + acc.rgb * (1.0 - a), a + acc.a * (1.0 - a));
}

// Output is premultiplied: opaque cells have alpha 1, so this equals mixing bg and fg.
@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy - u.origin;
    let size = vec2<f32>(u.grid) * u.cell;
    if p.x < 0.0 || p.y < 0.0 || p.x >= size.x || p.y >= size.y {
        if u.transparent != 0u {
            return vec4<f32>(0.0);
        }
        return vec4<f32>(unpack(u.margin), 1.0);
    }
    let cell = vec2<u32>(floor(p / u.cell));
    let c = cells[cell.y * u.grid.x + cell.x];
    let local = p - vec2<f32>(cell) * u.cell;
    var fg = unpack(c.y);
    var bg = unpack(c.z);
    if (c.w & FLAG_REVERSE) != 0u {
        let t = fg;
        fg = bg;
        bg = t;
    }
    if (c.w & FLAG_DIM) != 0u {
        fg = mix(bg, fg, 0.6);
    }
    var bga = 1.0;
    if u.transparent != 0u && (c.w & FLAG_NO_BG) != 0u && (c.w & FLAG_REVERSE) == 0u {
        bga = 0.0;
    }
    var acc = vec4<f32>(bg * bga, bga);
    if (c.x & GLYPH_PROCEDURAL) != 0u {
        let lp = vec2<u32>(floor(local));
        let n = proc_coverage(c.x & 0x1fffffu, u32(u.cell.x), u32(u.cell.y), lp.x, lp.y);
        acc = over(acc, fg, f32(n) / 16.0);
    } else if (c.x & GLYPH_ATLAS) != 0u {
        var texel = vec2<i32>(i32(c.x & 0x1fffu), i32((c.x >> 13u) & 0x1fffu)) + vec2<i32>(floor(local));
        if (c.w & FLAG_WIDE_RIGHT) != 0u {
            texel.x += i32(u.cell.x);
        }
        if (c.x & GLYPH_COLOUR) != 0u {
            let ink = textureLoad(colour_atlas, texel, 0);
            acc = over(acc, ink.rgb, ink.a);
        } else {
            let a = textureLoad(mask_atlas, texel, 0).r;
            acc = over(acc, fg, 1.0 - pow(1.0 - a, u.contrast));
        }
    }
    return over(acc, fg, underline(c.w, local));
}
