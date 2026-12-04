// Ray-traced lighting: a port of termarc-light's CPU tracer (same grid traversal, corner
// rule, sample pattern, rotation hash and adaptive sampling; keep them in step). One thread
// per light-map texel; each 8x8 workgroup first culls the lights that can reach its tile.

struct Params {
    // light map size (texels), occluder grid size (cells)
    map: vec2<u32>,
    occ: vec2<u32>,
    // units -> pixels for the light's layer: scale.xy, offset.zw
    xf: vec4<f32>,
    // ambient (linear rgb), light count
    ambient: vec3<f32>,
    count: u32,
    // pixels per texel, samples per light
    down: f32,
    samples: u32,
    _pad: vec2<u32>,
};

struct GLight {
    // pos.xy, radius, intensity
    a: vec4<f32>,
    // linear colour rgb, disc size
    b: vec4<f32>,
    // cone: direction, half angle, softness, enabled (1/0)
    c: vec4<f32>,
};

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> lights: array<GLight>;
@group(0) @binding(2) var occ: texture_2d<u32>;
@group(0) @binding(3) var out_map: texture_storage_2d<rgba16float, write>;

const DISC = array<vec2<f32>, 16>(
    vec2<f32>(0.3320, 0.4622), vec2<f32>(-0.5448, -0.8267), vec2<f32>(-0.8262, 0.3734),
    vec2<f32>(0.7022, -0.5714), vec2<f32>(-0.2130, -0.0962), vec2<f32>(-0.2493, 0.9536),
    vec2<f32>(0.9733, 0.2119), vec2<f32>(-0.9470, -0.2823), vec2<f32>(0.1307, -0.9767),
    vec2<f32>(0.4096, -0.0897), vec2<f32>(-0.3165, 0.4256), vec2<f32>(0.2318, 0.9574),
    vec2<f32>(0.1422, -0.4901), vec2<f32>(0.9720, -0.2346), vec2<f32>(0.7394, 0.6643),
    vec2<f32>(-0.6256, -0.0145),
);
const EARLY: u32 = 4u;
const TAU: f32 = 6.28318530717958647692;

fn blocks(x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || u32(x) >= P.occ.x || u32(y) >= P.occ.y {
        return false;
    }
    return textureLoad(occ, vec2<i32>(x, y), 0).r != 0u;
}

fn blocked(a: vec2<f32>, b: vec2<f32>) -> bool {
    var x = i32(floor(a.x));
    var y = i32(floor(a.y));
    let ex = i32(floor(b.x));
    let ey = i32(floor(b.y));
    let d = b - a;
    let step_x = select(-1, 1, d.x > 0.0);
    let step_y = select(-1, 1, d.y > 0.0);
    let inf = 1e30;
    var t_delta_x = inf;
    var t_delta_y = inf;
    var t_max_x = inf;
    var t_max_y = inf;
    if d.x != 0.0 {
        t_delta_x = abs(1.0 / d.x);
        let next_x = select(f32(x), f32(x) + 1.0, d.x > 0.0);
        t_max_x = (next_x - a.x) / d.x;
    }
    if d.y != 0.0 {
        t_delta_y = abs(1.0 / d.y);
        let next_y = select(f32(y), f32(y) + 1.0, d.y > 0.0);
        t_max_y = (next_y - a.y) / d.y;
    }
    let max_steps = abs(ex - x) + abs(ey - y) + 2;
    for (var i = 0; i < max_steps; i += 1) {
        if x == ex && y == ey {
            return false;
        }
        if t_max_x < t_max_y {
            x += step_x;
            t_max_x += t_delta_x;
        } else if t_max_y < t_max_x {
            y += step_y;
            t_max_y += t_delta_y;
        } else {
            if blocks(x + step_x, y) && blocks(x, y + step_y) {
                return true;
            }
            x += step_x;
            y += step_y;
            t_max_x += t_delta_x;
            t_max_y += t_delta_y;
        }
        if x == ex && y == ey {
            return false;
        }
        if blocks(x, y) {
            return true;
        }
    }
    return false;
}

fn texel_rotation(tx: u32, ty: u32) -> f32 {
    var h = (tx * 0x8da6b343u) ^ (ty * 0xd8163841u);
    h ^= h >> 16u;
    h *= 0x7feb352du;
    h ^= h >> 15u;
    h *= 0x846ca68bu;
    h ^= h >> 16u;
    return f32(h & 0xffffu) / 65536.0 * TAU;
}

fn attenuation(l: GLight, p: vec2<f32>) -> f32 {
    let d = distance(p, l.a.xy);
    let radius = l.a.z;
    if d >= radius || radius <= 0.0 {
        return 0.0;
    }
    let x = d / radius;
    let w = (1.0 - x * x) * (1.0 - x * x);
    var a = max(l.a.w, 0.0) * w;
    if l.c.w > 0.5 && d > 1e-6 {
        let dir = vec2<f32>(cos(l.c.x), sin(l.c.x));
        let c = dot(p - l.a.xy, dir) / d;
        let inner = cos(l.c.y);
        let outer = cos(l.c.y + max(l.c.z, 1e-4));
        let t = clamp((c - outer) / (inner - outer), 0.0, 1.0);
        a *= t * t * (3.0 - 2.0 * t);
    }
    return a;
}

fn visibility(l: GLight, p: vec2<f32>, tx: u32, ty: u32) -> f32 {
    let size = l.b.w;
    if size <= 0.0 {
        return select(1.0, 0.0, blocked(p, l.a.xy));
    }
    let n = clamp(P.samples, 1u, 16u);
    let angle = texel_rotation(tx, ty);
    let s = sin(angle);
    let c = cos(angle);
    let early = min(EARLY, n);
    var first = 0u;
    for (var k = 0u; k < early; k += 1u) {
        let o = DISC[k];
        let off = vec2<f32>(o.x * c - o.y * s, o.x * s + o.y * c) * size;
        if !blocked(p, l.a.xy + off) {
            first += 1u;
        }
    }
    if n > early && (first == 0u || first == early) {
        return select(1.0, 0.0, first == 0u);
    }
    var open = first;
    for (var k = early; k < n; k += 1u) {
        let o = DISC[k];
        let off = vec2<f32>(o.x * c - o.y * s, o.x * s + o.y * c) * size;
        if !blocked(p, l.a.xy + off) {
            open += 1u;
        }
    }
    return f32(open) / f32(n);
}

fn texel_unit(t: vec2<u32>) -> vec2<f32> {
    let px = (vec2<f32>(t) + vec2<f32>(0.5)) * P.down;
    return (px - P.xf.zw) / P.xf.xy;
}

const TILE_MAX: u32 = 256u;
var<workgroup> tile_lights: array<u32, TILE_MAX>;
var<workgroup> tile_count: atomic<u32>;

@compute @workgroup_size(8, 8)
fn trace(@builtin(global_invocation_id) gid: vec3<u32>,
         @builtin(local_invocation_index) li: u32,
         @builtin(workgroup_id) wid: vec3<u32>) {
    if li == 0u {
        atomicStore(&tile_count, 0u);
    }
    workgroupBarrier();
    // the tile's bounds in layer units (texel centres of its corners)
    let t0 = wid.xy * 8u;
    let u0 = texel_unit(t0);
    let u1 = texel_unit(t0 + vec2<u32>(7u, 7u));
    let lo = min(u0, u1);
    let hi = max(u0, u1);
    for (var i = li; i < P.count; i += 64u) {
        let l = lights[i];
        let q = clamp(l.a.xy, lo, hi);
        if distance(q, l.a.xy) < l.a.z {
            let slot = atomicAdd(&tile_count, 1u);
            if slot < TILE_MAX {
                tile_lights[slot] = i;
            }
        }
    }
    workgroupBarrier();
    let n = min(atomicLoad(&tile_count), TILE_MAX);
    // the CPU adds lights in list order: sort the tile's list (atomics fill it in any order)
    if li == 0u {
        for (var i = 1u; i < n; i += 1u) {
            let v = tile_lights[i];
            var j = i;
            while j > 0u && tile_lights[j - 1u] > v {
                tile_lights[j] = tile_lights[j - 1u];
                j -= 1u;
            }
            tile_lights[j] = v;
        }
    }
    workgroupBarrier();
    if gid.x >= P.map.x || gid.y >= P.map.y {
        return;
    }
    let p = texel_unit(gid.xy);
    var out = P.ambient;
    for (var j = 0u; j < n; j += 1u) {
        let l = lights[tile_lights[j]];
        let a = attenuation(l, p);
        if a <= 0.0 {
            continue;
        }
        let v = visibility(l, p, gid.x, gid.y);
        if v <= 0.0 {
            continue;
        }
        out += l.b.xyz * a * v;
    }
    textureStore(out_map, vec2<i32>(gid.xy), vec4<f32>(out, 1.0));
}

// --- composite: modulate (or add to) everything beneath with the light map ---

struct Comp {
    // clip rect in pixels
    clip: vec4<f32>,
    // pixels per texel, mode (0 multiply, 1 add), map size
    down: f32,
    mode: u32,
    map: vec2<u32>,
};

@group(0) @binding(0) var<uniform> C: Comp;
@group(0) @binding(1) var light_map: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

fn texel(x: i32, y: i32) -> vec3<f32> {
    let c = clamp(vec2<i32>(x, y), vec2<i32>(0), vec2<i32>(C.map) - vec2<i32>(1));
    return textureLoad(light_map, c, 0).rgb;
}

@fragment
fn fs_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = pos.xy;
    if px.x < C.clip.x || px.y < C.clip.y || px.x >= C.clip.z || px.y >= C.clip.w {
        discard;
    }
    // bilinear between texel centres, by hand (exactly reproducible on the CPU)
    let f = px / C.down - vec2<f32>(0.5);
    let i0 = vec2<i32>(floor(f));
    let t = f - floor(f);
    let top = mix(texel(i0.x, i0.y), texel(i0.x + 1, i0.y), t.x);
    let bot = mix(texel(i0.x, i0.y + 1), texel(i0.x + 1, i0.y + 1), t.x);
    let l = mix(top, bot, t.y);
    if C.mode == 0u {
        // blended as src*dst + dst*src: writing light/2 multiplies by light (0..2)
        return vec4<f32>(clamp(l, vec3<f32>(0.0), vec3<f32>(2.0)) * 0.5, 0.0);
    }
    return vec4<f32>(max(l, vec3<f32>(0.0)), 0.0);
}
