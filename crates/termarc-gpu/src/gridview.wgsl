// Grid-world 3D: a port of termarc-raycast's CPU caster (cast, blocked, sprite_hit,
// light_amount, trace_pixel; keep them in step; `cast` is cast_ray here, a WGSL keyword). One fragment per pixel of the view.

struct Params {
    // view rect and clip, in target pixels (min.xy, max.xy)
    dest: vec4<f32>,
    clip: vec4<f32>,
    cam: vec3<f32>,
    k: f32,          // tan(fov / 2)
    fwd: vec3<f32>,
    sprites: u32,
    right: vec3<f32>,
    lights: u32,
    up: vec3<f32>,
    samples: u32,
    ambient: vec3<f32>,
    fog_density: f32,
    fog: vec3<f32>,
    shadows: u32,
    world: vec2<u32>,
    tex_count: u32,
    _pad: u32,
};

struct GCell {
    floor: f32,
    ceil: f32,
    closed: f32,
    // wall | floor_tex << 8 | ceil_tex << 16 | flags << 24
    tex: u32,
};

struct GSprite {
    // pos.xyz, width
    a: vec4<f32>,
    // height, tex, bright, 0
    b: vec4<f32>,
    // linear tint
    tint: vec4<f32>,
};

struct GLight {
    // pos.xyz, radius
    a: vec4<f32>,
    // linear colour, intensity
    b: vec4<f32>,
    // size
    c: vec4<f32>,
};

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> cells: array<GCell>;
@group(0) @binding(2) var textures: texture_2d_array<f32>;
@group(0) @binding(3) var<storage, read> sprites: array<GSprite>;
@group(0) @binding(4) var<storage, read> lights: array<GLight>;

const INF: f32 = 1e30;
const FAR: f32 = 1e6;
const EPS: f32 = 1e-4;
const TEX: i32 = 64;
const SKY: u32 = 1u;
const DISC = array<vec2<f32>, 16>(
    vec2<f32>(0.3320, 0.4622), vec2<f32>(-0.5448, -0.8267), vec2<f32>(-0.8262, 0.3734),
    vec2<f32>(0.7022, -0.5714), vec2<f32>(-0.2130, -0.0962), vec2<f32>(-0.2493, 0.9536),
    vec2<f32>(0.9733, 0.2119), vec2<f32>(-0.9470, -0.2823), vec2<f32>(0.1307, -0.9767),
    vec2<f32>(0.4096, -0.0897), vec2<f32>(-0.3165, 0.4256), vec2<f32>(0.2318, 0.9574),
    vec2<f32>(0.1422, -0.4901), vec2<f32>(0.9720, -0.2346), vec2<f32>(0.7394, 0.6643),
    vec2<f32>(-0.6256, -0.0145),
);
const EARLY: u32 = 2u;
const TAU: f32 = 6.28318530717958647692;

fn texel_rotation(tx: u32, ty: u32) -> f32 {
    var h = (tx * 0x8da6b343u) ^ (ty * 0xd8163841u);
    h ^= h >> 16u;
    h *= 0x7feb352du;
    h ^= h >> 15u;
    h *= 0x846ca68bu;
    h ^= h >> 16u;
    return f32(h & 0xffffu) / 65536.0 * TAU;
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn fract_(v: f32) -> f32 {
    return v - floor(v);
}

fn unit(v: vec3<f32>) -> vec3<f32> {
    let l = sqrt(dot(v, v));
    if l > 0.0 {
        return v * (1.0 / l);
    }
    return v;
}

struct Cell {
    ok: bool,
    floor: f32,
    top: f32,
    closed: f32,
    tex: u32,
};

fn cell_at(x: i32, y: i32) -> Cell {
    var c: Cell;
    if x < 0 || y < 0 || u32(x) >= P.world.x || u32(y) >= P.world.y {
        c.ok = false;
        return c;
    }
    let g = cells[u32(y) * P.world.x + u32(x)];
    c.ok = true;
    c.floor = g.floor;
    c.closed = g.closed;
    c.tex = g.tex;
    let k = clamp(g.closed, 0.0, 1.0);
    if k <= 0.0 {
        c.top = g.ceil;
    } else {
        c.top = g.ceil - max(g.ceil - g.floor, 0.0) * k;
    }
    return c;
}

const S_NONE: u32 = 0u;
const S_WALL: u32 = 1u;
const S_FLOOR: u32 = 2u;
const S_CEIL: u32 = 3u;
const S_SKY: u32 = 4u;

struct Hit {
    surface: u32,
    t: f32,
    pos: vec3<f32>,
    normal: vec3<f32>,
    tex: u32,
    uv: vec2<f32>,
};

fn cast_ray(o: vec3<f32>, d: vec3<f32>, max_t: f32) -> Hit {
    var h: Hit;
    h.surface = S_NONE;
    var x = i32(floor(o.x));
    var y = i32(floor(o.y));
    let step_x = select(-1, 1, d.x > 0.0);
    let step_y = select(-1, 1, d.y > 0.0);
    var t_delta_x = INF;
    var t_delta_y = INF;
    var t_max_x = INF;
    var t_max_y = INF;
    if d.x != 0.0 {
        t_delta_x = abs(1.0 / d.x);
    }
    if d.y != 0.0 {
        t_delta_y = abs(1.0 / d.y);
    }
    if d.x > 0.0 {
        t_max_x = (f32(x) + 1.0 - o.x) / d.x;
    } else if d.x < 0.0 {
        t_max_x = (f32(x) - o.x) / d.x;
    }
    if d.y > 0.0 {
        t_max_y = (f32(y) + 1.0 - o.y) / d.y;
    } else if d.y < 0.0 {
        t_max_y = (f32(y) - o.y) / d.y;
    }
    var t_enter = 0.0;
    var side = 0;
    let max_steps = i32(P.world.x) + i32(P.world.y) + 4;
    for (var i = 0; i < max_steps; i += 1) {
        if t_enter > max_t {
            return h;
        }
        let c = cell_at(x, y);
        var wall = !c.ok;
        var wall_tex = 0u;
        if c.ok {
            let z_enter = o.z + d.z * t_enter;
            if side != 0 && (z_enter < c.floor || z_enter > c.top) {
                wall = true;
                wall_tex = c.tex & 0xffu;
            }
        }
        if wall {
            let pos = o + d * t_enter;
            h.surface = S_WALL;
            h.t = t_enter;
            h.pos = pos;
            h.tex = wall_tex;
            if side == 1 {
                h.normal = vec3<f32>(f32(-step_x), 0.0, 0.0);
                let u = fract_(pos.y);
                h.uv = vec2<f32>(select(u, 1.0 - u, h.normal.x > 0.0), 1.0 - fract_(pos.z));
            } else {
                h.normal = vec3<f32>(0.0, f32(-step_y), 0.0);
                let u = fract_(pos.x);
                h.uv = vec2<f32>(select(u, 1.0 - u, h.normal.y < 0.0), 1.0 - fract_(pos.z));
            }
            return h;
        }
        let t_exit = min(t_max_x, t_max_y);
        let z_exit = o.z + d.z * t_exit;
        if d.z < 0.0 && z_exit < c.floor {
            let t = max((c.floor - o.z) / d.z, t_enter);
            if t > max_t {
                return h;
            }
            let pos = o + d * t;
            h.surface = S_FLOOR;
            h.t = t;
            h.pos = pos;
            h.normal = vec3<f32>(0.0, 0.0, 1.0);
            h.tex = (c.tex >> 8u) & 0xffu;
            h.uv = vec2<f32>(fract_(pos.x), fract_(pos.y));
            return h;
        }
        if d.z > 0.0 && z_exit > c.top {
            let t = max((c.top - o.z) / d.z, t_enter);
            if t > max_t {
                return h;
            }
            let pos = o + d * t;
            let door = c.closed > 0.0;
            let sky = !door && ((c.tex >> 24u) & SKY) != 0u;
            h.surface = select(S_CEIL, S_SKY, sky);
            h.t = t;
            h.pos = pos;
            h.normal = select(vec3<f32>(0.0, 0.0, -1.0), vec3<f32>(0.0), sky);
            h.tex = select((c.tex >> 16u) & 0xffu, c.tex & 0xffu, door);
            h.uv = vec2<f32>(fract_(pos.x), fract_(pos.y));
            return h;
        }
        if t_max_x <= t_max_y {
            x += step_x;
            t_enter = t_max_x;
            t_max_x += t_delta_x;
            side = 1;
        } else {
            y += step_y;
            t_enter = t_max_y;
            t_max_y += t_delta_y;
            side = 2;
        }
    }
    return h;
}

fn blocked(a: vec3<f32>, b: vec3<f32>) -> bool {
    let d = b - a;
    var x = i32(floor(a.x));
    var y = i32(floor(a.y));
    let ex = i32(floor(b.x));
    let ey = i32(floor(b.y));
    let step_x = select(-1, 1, d.x > 0.0);
    let step_y = select(-1, 1, d.y > 0.0);
    var t_delta_x = INF;
    var t_delta_y = INF;
    var t_max_x = INF;
    var t_max_y = INF;
    if d.x != 0.0 {
        t_delta_x = abs(1.0 / d.x);
    }
    if d.y != 0.0 {
        t_delta_y = abs(1.0 / d.y);
    }
    if d.x > 0.0 {
        t_max_x = (f32(x) + 1.0 - a.x) / d.x;
    } else if d.x < 0.0 {
        t_max_x = (f32(x) - a.x) / d.x;
    }
    if d.y > 0.0 {
        t_max_y = (f32(y) + 1.0 - a.y) / d.y;
    } else if d.y < 0.0 {
        t_max_y = (f32(y) - a.y) / d.y;
    }
    var s_enter = 0.0;
    let max_steps = abs(ex - x) + abs(ey - y) + 2;
    for (var i = 0; i < max_steps; i += 1) {
        let c = cell_at(x, y);
        if !c.ok {
            return true;
        }
        let s_exit = min(min(t_max_x, t_max_y), 1.0);
        let z0 = a.z + d.z * s_enter;
        let z1 = a.z + d.z * s_exit;
        if min(z0, z1) < c.floor - EPS || max(z0, z1) > c.top + EPS {
            return true;
        }
        if x == ex && y == ey {
            return false;
        }
        if t_max_x <= t_max_y {
            x += step_x;
            s_enter = t_max_x;
            t_max_x += t_delta_x;
        } else {
            y += step_y;
            s_enter = t_max_y;
            t_max_y += t_delta_y;
        }
    }
    return false;
}

fn texel(id: u32, u: f32, v: f32) -> vec4<f32> {
    if P.tex_count == 0u {
        return vec4<f32>(0.5, 0.5, 0.5, 1.0);
    }
    let layer = min(id, P.tex_count - 1u);
    let tx = clamp(i32(floor(u * f32(TEX))), 0, TEX - 1);
    let ty = clamp(i32(floor(v * f32(TEX))), 0, TEX - 1);
    let c = textureLoad(textures, vec2<i32>(tx, ty), i32(layer), 0);
    return vec4<f32>(srgb_to_linear(c.r), srgb_to_linear(c.g), srgb_to_linear(c.b), c.a);
}

fn falloff(d: f32, radius: f32) -> f32 {
    if d >= radius || radius <= 0.0 {
        return 0.0;
    }
    let x = d / radius;
    return (1.0 - x * x) * (1.0 - x * x);
}

fn light_amount(l: GLight, p: vec3<f32>, n: vec3<f32>, hx: u32, hy: u32) -> f32 {
    let to = l.a.xyz - p;
    let dist = sqrt(dot(to, to));
    let a = falloff(dist, l.a.w) * max(l.b.w, 0.0);
    if a <= 0.0 {
        return 0.0;
    }
    var lambert = 1.0;
    if any(n != vec3<f32>(0.0)) {
        lambert = max(dot(n, to) / max(dist, 1e-6), 0.0);
    }
    if lambert <= 0.0 {
        return 0.0;
    }
    if P.shadows == 0u {
        return a * lambert;
    }
    let start = p + n * 1e-3;
    let size = l.c.x;
    var vis = 1.0;
    if size <= 0.0 {
        vis = select(1.0, 0.0, blocked(start, l.a.xyz));
    } else {
        let count = clamp(P.samples, 1u, 16u);
        let angle = texel_rotation(hx, hy);
        let s = sin(angle);
        let c = cos(angle);
        let early = min(EARLY, count);
        var first = 0u;
        for (var k = 0u; k < early; k += 1u) {
            let o = DISC[k];
            let off = vec3<f32>(o.x * c - o.y * s, o.x * s + o.y * c, 0.0) * size;
            if !blocked(start, l.a.xyz + off) {
                first += 1u;
            }
        }
        if count > early && (first == 0u || first == early) {
            vis = select(1.0, 0.0, first == 0u);
        } else {
            var open = first;
            for (var k = early; k < count; k += 1u) {
                let o = DISC[k];
                let off = vec3<f32>(o.x * c - o.y * s, o.x * s + o.y * c, 0.0) * size;
                if !blocked(start, l.a.xyz + off) {
                    open += 1u;
                }
            }
            vis = f32(open) / f32(count);
        }
    }
    return a * lambert * vis;
}

fn apply_fog(c: vec3<f32>, t: f32) -> vec3<f32> {
    if P.fog_density <= 0.0 {
        return c;
    }
    let f = 1.0 - exp(-P.fog_density * t);
    return c + (P.fog - c) * f;
}

fn trace(sx: f32, sy: f32, aspect: f32, hx: u32, hy: u32) -> vec3<f32> {
    let o = P.cam;
    let d = unit(P.fwd + P.right * (sx * P.k) + P.up * (sy * P.k / aspect));
    let hit = cast_ray(o, d, FAR);
    var t_hit = FAR;
    if hit.surface != S_NONE {
        t_hit = hit.t;
    }
    // the nearest opaque sprite in front of the hit
    let fwd = unit(vec3<f32>(P.fwd.x, P.fwd.y, 0.0));
    let denom = dot(d, fwd);
    var best_t = -1.0;
    var best_i = 0u;
    var best_uv = vec2<f32>(0.0);
    if denom > 1e-6 {
        for (var i = 0u; i < P.sprites; i += 1u) {
            let s = sprites[i];
            let t = dot(s.a.xyz - o, fwd) / denom;
            if t <= 0.0 || t >= t_hit || (best_t >= 0.0 && t >= best_t) {
                continue;
            }
            let h = o + d * t;
            let u = dot(h - s.a.xyz, P.right) / s.a.w + 0.5;
            let v = (s.a.z + s.b.x - h.z) / s.b.x;
            if u < 0.0 || u >= 1.0 || v < 0.0 || v >= 1.0 {
                continue;
            }
            if texel(u32(s.b.y), u, v).a < 0.5 {
                continue;
            }
            best_t = t;
            best_i = i;
            best_uv = vec2<f32>(u, v);
        }
    }
    if best_t >= 0.0 {
        let s = sprites[best_i];
        let tx = texel(u32(s.b.y), best_uv.x, best_uv.y);
        let albedo = tx.rgb * s.tint.rgb;
        if s.b.z > 0.5 {
            return apply_fog(albedo, best_t);
        }
        let p = o + d * best_t;
        var l = P.ambient;
        for (var i = 0u; i < P.lights; i += 1u) {
            let li = lights[i];
            let to = li.a.xyz - p;
            let a = falloff(sqrt(dot(to, to)), li.a.w) * max(li.b.w, 0.0);
            if a > 0.0 {
                l += li.b.xyz * a;
            }
        }
        return apply_fog(albedo * l, best_t);
    }
    if hit.surface == S_NONE || hit.surface == S_SKY {
        return P.fog;
    }
    let tx = texel(hit.tex, hit.uv.x, hit.uv.y);
    let glow = 1.0 - tx.a;
    var l = P.ambient;
    for (var i = 0u; i < P.lights; i += 1u) {
        let a = light_amount(lights[i], hit.pos, hit.normal, hx, hy);
        if a > 0.0 {
            l += lights[i].b.xyz * a;
        }
    }
    return apply_fog(tx.rgb * (l * (1.0 - glow) + glow), hit.t);
}

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_view(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = pos.xy;
    if px.x < P.clip.x || px.y < P.clip.y || px.x >= P.clip.z || px.y >= P.clip.w {
        discard;
    }
    if px.x < P.dest.x || px.y < P.dest.y || px.x >= P.dest.z || px.y >= P.dest.w {
        discard;
    }
    let w = P.dest.z - P.dest.x;
    let h = P.dest.w - P.dest.y;
    let sx = 2.0 * (px.x - P.dest.x) / w - 1.0;
    let sy = 1.0 - 2.0 * (px.y - P.dest.y) / h;
    let c = trace(sx, sy, w / h, u32(floor(px.x)), u32(floor(px.y)));
    return vec4<f32>(min(c, vec3<f32>(1.0)), 1.0);
}
