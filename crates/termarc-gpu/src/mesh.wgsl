// Triangle meshes (termarc-mesh): an instanced, depth-tested pass into an offscreen HDR
// target per scene. Every formula here is termarc_mesh's, line for line, so the GPU and the
// CPU renderer can be compared pixel by pixel:
// - texture filtering: raster::surface and MeshTexture::sample
// - lighting: shade::Shading::light
// - fog and light shafts: shade::Shading::atmosphere
// - shadows: shadow::lit

const PI: f32 = 3.14159265358979;
const SHAFT_STEPS: u32 = 12u;
const FOG_G: f32 = 0.55;
const DEPTH_BIAS: f32 = 0.0008;
const NORMAL_OFFSET: f32 = 1.5;

struct Lamp {
    // position, range
    pos_r: vec4<f32>,
    // linear colour × intensity
    color: vec4<f32>,
};

struct Globals {
    view_proj: mat4x4<f32>,
    // xyz, w: one pixel's angle
    eye: vec4<f32>,
    // xyz, w: 1 for the simple quality
    forward: vec4<f32>,
    // xyz, w: tan(fov/2) × aspect
    right: vec4<f32>,
    // xyz, w: tan(fov/2)
    up: vec4<f32>,
    // direction to the sun, w: light-shaft strength
    to_sun: vec4<f32>,
    // sun colour × intensity, w: environment intensity
    sun: vec4<f32>,
    // ambient colour, w: 1 with an environment
    ambient: vec4<f32>,
    // fog colour, w: density
    fog: vec4<f32>,
    // fog falloff, fog height, lamps, cascades
    fog2: vec4<f32>,
    // sky colour, w: shadow-map resolution
    sky: vec4<f32>,
    // target width and height
    size: vec4<f32>,
    cascades: array<mat4x4<f32>, 3>,
    splits: vec4<f32>,
    texels: vec4<f32>,
    lamps: array<Lamp, 64>,
};

struct EnvMeta {
    // per level: offset into env_data, width, height
    levels: array<vec4<u32>, 16>,
    // x: levels
    count: vec4<u32>,
    sh: array<vec4<f32>, 9>,
};

@group(0) @binding(0) var<uniform> G: Globals;
@group(0) @binding(1) var shadow_maps: texture_depth_2d_array;
@group(1) @binding(0) var tex_base: texture_2d<f32>;
@group(1) @binding(1) var tex_normal: texture_2d<f32>;
@group(1) @binding(2) var tex_arm: texture_2d<f32>;
@group(2) @binding(0) var<storage, read> env_data: array<vec4<f32>>;
@group(2) @binding(1) var<uniform> E: EnvMeta;

struct VsIn {
    @builtin(instance_index) instance: u32,
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) density: f32,
    @location(5) joints: vec4<u32>,
    @location(6) weights: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) density: f32,
    @location(5) @interpolate(flat) tangent_w: f32,
    @location(6) @interpolate(flat) color: vec4<f32>,
    @location(7) @interpolate(flat) flags: vec4<f32>,
    @location(8) @interpolate(flat) pbr: vec4<f32>,
    @location(9) @interpolate(flat) emissive: vec4<f32>,
};

@vertex
fn vs_mesh(v: VsIn) -> VsOut {
    let inst = instances[v.instance];
    // skinning first (raster::setup_range), then the instance's transform
    var pos = vec4<f32>(v.pos, 1.0);
    var nrm = v.normal;
    var tan = v.tangent.xyz;
    if inst.skin.y != 0u {
        let s = skin_matrix(inst.skin, v.joints, v.weights);
        pos = s * pos;
        nrm = (s * vec4<f32>(nrm, 0.0)).xyz;
        tan = (s * vec4<f32>(tan, 0.0)).xyz;
    }
    let nm = mat3x3<f32>(inst.n0.xyz, inst.n1.xyz, inst.n2.xyz);
    let world = inst.model * vec4<f32>(pos.xyz, 1.0);
    var o: VsOut;
    o.clip = G.view_proj * world;
    o.world = world.xyz;
    o.normal = nm * nrm;
    o.uv = v.uv;
    o.tangent = (inst.model * vec4<f32>(tan, 0.0)).xyz;
    o.tangent_w = v.tangent.w;
    o.density = v.density;
    o.color = inst.color;
    o.flags = inst.flags;
    o.pbr = inst.pbr;
    o.emissive = inst.emissive;
    return o;
}

// ---- textures: MeshTexture::{texel, bilinear, sample}

fn wrap(a: i32, n: i32) -> i32 {
    return ((a % n) + n) % n;
}

fn bilinear(t: texture_2d<f32>, level: u32, uv: vec2<f32>) -> vec4<f32> {
    let d = vec2<i32>(textureDimensions(t, level));
    let u = (uv.x - floor(uv.x)) * f32(d.x) - 0.5;
    let v = (uv.y - floor(uv.y)) * f32(d.y) - 0.5;
    let x0 = floor(u);
    let y0 = floor(v);
    let fx = u - x0;
    let fy = v - y0;
    let xi = i32(x0);
    let yi = i32(y0);
    let l = i32(level);
    let a = textureLoad(t, vec2<i32>(wrap(xi, d.x), wrap(yi, d.y)), l);
    let b = textureLoad(t, vec2<i32>(wrap(xi + 1, d.x), wrap(yi, d.y)), l);
    let c = textureLoad(t, vec2<i32>(wrap(xi, d.x), wrap(yi + 1, d.y)), l);
    let e = textureLoad(t, vec2<i32>(wrap(xi + 1, d.x), wrap(yi + 1, d.y)), l);
    let top = a + (b - a) * fx;
    let bot = c + (e - c) * fx;
    return top + (bot - top) * fy;
}

fn sample_tex(t: texture_2d<f32>, uv: vec2<f32>, lod_in: f32) -> vec4<f32> {
    let top = textureNumLevels(t) - 1u;
    var lod = lod_in;
    if !(lod >= -3.0e38 && lod <= 3.0e38) {
        lod = 0.0;
    }
    lod = clamp(lod, 0.0, f32(top));
    let l0 = floor(lod);
    let f = lod - l0;
    let a = bilinear(t, u32(l0), uv);
    if f <= 0.0 {
        return a;
    }
    let b = bilinear(t, min(u32(l0) + 1u, top), uv);
    return a + (b - a) * f;
}

fn tex_size(t: texture_2d<f32>) -> f32 {
    let d = textureDimensions(t, 0);
    return f32(max(d.x, d.y));
}

// Shading::texture_lod
fn texture_lod(density: f32, size: f32, dist: f32, ndv: f32) -> f32 {
    let footprint = density * size * dist * G.eye.w / max(abs(ndv), 0.25);
    return log2(max(footprint, 1e-8));
}

// ---- the environment: env::Environment

fn env_texel(level: u32, x: i32, y: i32) -> vec3<f32> {
    let l = E.levels[level];
    let w = i32(l.y);
    let h = i32(l.z);
    let xx = wrap(x, w);
    let yy = clamp(y, 0, h - 1);
    return env_data[l.x + u32(yy * w + xx)].rgb;
}

fn env_bilinear(level: u32, u: f32, v: f32) -> vec3<f32> {
    let l = E.levels[level];
    let x = (u - floor(u)) * f32(l.y) - 0.5;
    let y = v * f32(l.z) - 0.5;
    let x0 = floor(x);
    let y0 = floor(y);
    let fx = x - x0;
    let fy = y - y0;
    let xi = i32(x0);
    let yi = i32(y0);
    let a = env_texel(level, xi, yi);
    let b = env_texel(level, xi + 1, yi);
    let c = env_texel(level, xi, yi + 1);
    let e = env_texel(level, xi + 1, yi + 1);
    let top = a + (b - a) * fx;
    let bot = c + (e - c) * fx;
    return top + (bot - top) * fy;
}

fn env_sample(d: vec3<f32>, lod_in: f32) -> vec3<f32> {
    let u = 0.5 + atan2(d.y, d.x) / (2.0 * PI);
    let v = acos(clamp(d.z, -1.0, 1.0)) / PI;
    let top = f32(E.count.x - 1u);
    let lod = clamp(lod_in, 0.0, top);
    let l0 = floor(lod);
    let f = lod - l0;
    let a = env_bilinear(u32(l0), u, v);
    if f <= 0.0 {
        return a;
    }
    let b = env_bilinear(u32(l0) + 1u, u, v);
    return a + (b - a) * f;
}

fn irradiance(n: vec3<f32>) -> vec3<f32> {
    let x = n.x;
    let y = n.y;
    let z = n.z;
    var b: array<f32, 9>;
    b[0] = 0.282095;
    b[1] = 0.488603 * y;
    b[2] = 0.488603 * z;
    b[3] = 0.488603 * x;
    b[4] = 1.092548 * x * y;
    b[5] = 1.092548 * y * z;
    b[6] = 0.315392 * (3.0 * z * z - 1.0);
    b[7] = 1.092548 * x * z;
    b[8] = 0.546274 * (x * x - y * y);
    var s = vec3<f32>(0.0);
    for (var i = 0u; i < 9u; i++) {
        s += E.sh[i].rgb * b[i];
    }
    return max(s, vec3<f32>(0.0));
}

// ---- shadows: shadow::lit

fn shadow_lit(world: vec3<f32>, normal: vec3<f32>, depth: f32, filtered: bool) -> f32 {
    let n = u32(G.fog2.w);
    var k = 99u;
    for (var i = 0u; i < n; i++) {
        if depth <= G.splits[i] {
            k = i;
            break;
        }
    }
    if k == 99u {
        return 1.0;
    }
    let p = world + normal * (G.texels[k] * NORMAL_OFFSET);
    let q = G.cascades[k] * vec4<f32>(p, 1.0);
    let u = q.x * 0.5 + 0.5;
    let v = 0.5 - q.y * 0.5;
    if !(u >= 0.0 && u < 1.0) || !(v >= 0.0 && v < 1.0) || q.z > 1.0 {
        return 1.0;
    }
    let r = G.sky.w;
    let res = i32(r);
    let x = i32(floor(u * r));
    let y = i32(floor(v * r));
    if !filtered {
        let d = textureLoad(shadow_maps, vec2<i32>(clamp(x, 0, res - 1), clamp(y, 0, res - 1)), i32(k), 0);
        return select(0.0, 1.0, q.z - DEPTH_BIAS <= d);
    }
    var sum = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let tx = clamp(x + dx, 0, res - 1);
            let ty = clamp(y + dy, 0, res - 1);
            let d = textureLoad(shadow_maps, vec2<i32>(tx, ty), i32(k), 0);
            sum += select(0.0, 1.0, q.z - DEPTH_BIAS <= d);
        }
    }
    return sum / 9.0;
}

// ---- lighting: Shading::light

// One light's BRDF × n·l per unit radiance (0 when it's behind the surface).
fn brdf(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, ndv: f32, rough: f32, f0: vec3<f32>, diff: vec3<f32>) -> vec3<f32> {
    let ndl = dot(n, l);
    if ndl <= 0.0 {
        return vec3<f32>(0.0);
    }
    let hv = normalize(l + v);
    let ndh = max(dot(n, hv), 0.0);
    let vdh = max(dot(v, hv), 0.0);
    let a = rough * rough;
    let a2 = a * a;
    let dd = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * dd * dd);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let g = (ndv / (ndv * (1.0 - k) + k)) * (ndl / (ndl * (1.0 - k) + k));
    let fw = pow(1.0 - vdh, 5.0);
    let f = f0 + (vec3<f32>(1.0) - f0) * fw;
    let spec = d * g * f / (4.0 * ndv * ndl + 1e-4);
    return ((vec3<f32>(1.0) - f) * diff + PI * spec) * ndl;
}

struct Surface {
    albedo: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    ao: f32,
    emissive: vec3<f32>,
};

fn light(s: Surface, world: vec3<f32>, sun_vis: f32) -> vec3<f32> {
    let n = s.normal;
    let v = normalize(G.eye.xyz - world);
    let ndv = max(dot(n, v), 1e-4);
    let rough = clamp(s.roughness, 0.045, 1.0);
    let metal = clamp(s.metallic, 0.0, 1.0);
    let f0 = vec3<f32>(0.04) + (s.albedo - vec3<f32>(0.04)) * metal;
    let diff = s.albedo * (1.0 - metal);
    var out = vec3<f32>(0.0);
    if sun_vis > 0.0 {
        out += brdf(n, v, G.to_sun.xyz, ndv, rough, f0, diff) * (G.sun.rgb * sun_vis);
    }
    let lamps = u32(G.fog2.z);
    for (var i = 0u; i < lamps; i++) {
        let lamp = G.lamps[i];
        let dv = lamp.pos_r.xyz - world;
        let dist = length(dv);
        if dist >= lamp.pos_r.w || dist <= 1e-6 {
            continue;
        }
        let x = dist / lamp.pos_r.w;
        let window = max(1.0 - x * x * x * x, 0.0);
        let fall = window * window / (dist * dist + 0.25);
        out += brdf(n, v, dv / dist, ndv, rough, f0, diff) * (lamp.color.rgb * fall);
    }
    if G.ambient.w > 0.5 {
        let irr = irradiance(n);
        let r = n * (2.0 * dot(n, v)) - v;
        var spec = vec3<f32>(0.0);
        if G.forward.w < 0.5 {
            spec = env_sample(r, rough * f32(E.count.x - 1u));
        }
        let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
        let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
        let rr = rough * c0 + c1;
        let a004 = min(rr.x * rr.x, exp2(-9.28 * ndv)) * rr.x + rr.y;
        let ea = -1.04 * a004 + rr.z;
        let eb = 1.04 * a004 + rr.w;
        let e = f0 * ea + eb;
        out += (diff * irr + spec * e) * s.ao * G.sun.w;
    } else {
        out += s.albedo * G.ambient.rgb * s.ao;
    }
    return out + s.emissive;
}

// ---- atmosphere: Shading::{fog_depth, atmosphere}

fn fog_depth(p: vec3<f32>) -> f32 {
    let eye = G.eye.xyz;
    let d = length(p - eye);
    let base = G.fog.w * exp(-G.fog2.x * (eye.z - G.fog2.y));
    let dz = (p.z - eye.z) * G.fog2.x;
    var k = 1.0;
    if abs(dz) > 1e-4 {
        k = (1.0 - exp(-dz)) / dz;
    }
    return base * d * k;
}

fn ign(x: u32, y: u32) -> f32 {
    let v = 0.06711056 * f32(x) + 0.00583715 * f32(y);
    let f = 52.982918 * (v - floor(v));
    return f - floor(f);
}

fn hg(c: f32) -> f32 {
    let g = FOG_G;
    let d = 1.0 + g * g - 2.0 * g * c;
    return (1.0 - g * g) / (4.0 * PI * d * sqrt(d));
}

fn atmosphere(color: vec3<f32>, p: vec3<f32>, x: u32, y: u32) -> vec3<f32> {
    if G.fog.w <= 0.0 {
        return color;
    }
    let f = 1.0 - exp(-fog_depth(p));
    var out = color + (G.fog.rgb - color) * f;
    if G.to_sun.w > 0.0 && G.fog2.w > 0.0 {
        let eye = G.eye.xyz;
        let dither = ign(x, y);
        let seg = p - eye;
        let len = length(seg);
        let dir = seg / max(len, 1e-6);
        var acc = 0.0;
        for (var i = 0u; i < SHAFT_STEPS; i++) {
            let t = (f32(i) + dither) / f32(SHAFT_STEPS);
            let q = eye + seg * t;
            let depth = dot(q - eye, G.forward.xyz);
            let lit = shadow_lit(q, vec3<f32>(0.0), depth, false);
            let dens = G.fog.w * exp(-G.fog2.x * (q.z - G.fog2.y));
            acc += lit * dens;
        }
        let scatter = acc * len / f32(SHAFT_STEPS) * hg(dot(dir, G.to_sun.xyz)) * G.to_sun.w;
        out += G.sun.rgb * scatter;
    }
    return out;
}

// ---- the fragment: raster::draw_band

// Opaque materials: no discard anywhere, so tile-based GPUs can skip hidden fragments.
@fragment
fn fs_mesh(i: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(shade(i).rgb, 1.0);
}

// Materials whose texture can cut pixels out.
@fragment
fn fs_mesh_cutout(i: VsOut) -> @location(0) vec4<f32> {
    let c = shade(i);
    if c.a < 0.0 {
        discard;
    }
    return c;
}

// The pixel's colour, or alpha −1 where the base texture cuts it out.
fn shade(i: VsOut) -> vec4<f32> {
    let eye = G.eye.xyz;
    let world = i.world;
    let dist = length(world - eye);
    if i.flags.x > 0.5 {
        var c = i.color.rgb;
        if i.flags.y > 0.5 {
            let s = sample_tex(tex_base, i.uv, texture_lod(i.density, tex_size(tex_base), dist, 1.0));
            if s.a < 0.5 {
                return vec4<f32>(0.0, 0.0, 0.0, -1.0);
            }
            c = c * s.rgb;
        }
        return vec4<f32>(c, 1.0);
    }
    let geo = normalize(i.normal);
    let ndv = dot(geo, (eye - world) / max(dist, 1e-6));
    var albedo = i.color.rgb;
    if i.flags.y > 0.5 {
        let s = sample_tex(tex_base, i.uv, texture_lod(i.density, tex_size(tex_base), dist, ndv));
        if s.a < 0.5 {
            return vec4<f32>(0.0, 0.0, 0.0, -1.0);
        }
        albedo = albedo * s.rgb;
    }
    var normal = geo;
    if i.flags.z > 0.5 {
        let s = sample_tex(tex_normal, i.uv, texture_lod(i.density, tex_size(tex_normal), dist, ndv));
        let tn = s.xyz * 2.0 - vec3<f32>(1.0);
        let tv = i.tangent;
        let tt = normalize(tv - geo * dot(geo, tv));
        let bt = cross(geo, tt) * i.tangent_w;
        let m = tt * tn.x + bt * tn.y + geo * tn.z;
        let n = normalize(m);
        let l2 = dot(n, n);
        if l2 > 0.5 && l2 < 2.0 {
            normal = n;
        }
    }
    var ao = 1.0;
    var rough = i.pbr.x;
    var metal = i.pbr.y;
    if i.flags.w > 0.5 {
        let s = sample_tex(tex_arm, i.uv, texture_lod(i.density, tex_size(tex_arm), dist, ndv));
        ao = s.x;
        rough = rough * s.y;
        metal = metal * s.z;
    }
    var surf: Surface;
    surf.albedo = albedo;
    surf.normal = normal;
    surf.roughness = rough;
    surf.metallic = metal;
    surf.ao = ao;
    surf.emissive = i.emissive.rgb;
    let depth = dot(world - eye, G.forward.xyz);
    let vis = shadow_lit(world, geo, depth, G.forward.w < 0.5);
    let lit = light(surf, world, vis);
    let px = vec2<u32>(floor(i.clip.xy));
    return vec4<f32>(atmosphere(lit, world, px.x, px.y), 1.0);
}

// ---- the background: Shading::{ray, background}, drawn where the depth is still clear

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 1.0, 1.0);
}

@fragment
fn fs_sky(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = floor(pos.xy);
    let sx = 2.0 * (p.x + 0.5) / G.size.x - 1.0;
    let sy = 1.0 - 2.0 * (p.y + 0.5) / G.size.y;
    let d = normalize(G.forward.xyz + G.right.xyz * (sx * G.right.w) + G.up.xyz * (sy * G.up.w));
    return vec4<f32>(env_sample(d, 0.0) * G.sun.w, 1.0);
}
