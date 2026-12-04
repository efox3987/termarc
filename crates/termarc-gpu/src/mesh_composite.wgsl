// A mesh scene's post-processing and its copy into the frame (termarc_mesh::post):
// - fs_down builds the bloom chain: a bright pass, then 2×2 box downsamples
// - fs_composite adds the bloom, exposes, tone maps, grades, and writes the scene's pixels
//   at its place in the draw order

struct Comp {
    // the scene's pixel grid origin (x0, y0) and size (w, h) in target pixels
    grid: vec4<f32>,
    clip: vec4<f32>,
    // the destination box (min.xy, max.xy): pixel centres inside it are covered
    dest: vec4<f32>,
    // exposure, bloom strength, bloom threshold, tone mapping (1 = on)
    post: vec4<f32>,
    // saturation, bloom levels
    post2: vec4<f32>,
    // linear tint
    tint: vec4<f32>,
};

@group(0) @binding(0) var<uniform> C: Comp;
@group(0) @binding(1) var scene_px: texture_2d<f32>;
@group(0) @binding(2) var bloom0: texture_2d<f32>;
@group(0) @binding(3) var bloom1: texture_2d<f32>;
@group(0) @binding(4) var bloom2: texture_2d<f32>;
@group(0) @binding(5) var bloom3: texture_2d<f32>;
@group(0) @binding(6) var bloom4: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

// post::bloom_at, one level
fn level(t: texture_2d<f32>, g: vec2<f32>) -> vec3<f32> {
    let d = vec2<i32>(textureDimensions(t));
    let u = (g.x + 0.5) * f32(d.x) / C.grid.z - 0.5;
    let v = (g.y + 0.5) * f32(d.y) / C.grid.w - 0.5;
    let x0 = floor(u);
    let y0 = floor(v);
    let fx = u - x0;
    let fy = v - y0;
    let xi = i32(x0);
    let yi = i32(y0);
    let hi = d - vec2<i32>(1);
    let a = textureLoad(t, clamp(vec2<i32>(xi, yi), vec2<i32>(0), hi), 0).rgb;
    let b = textureLoad(t, clamp(vec2<i32>(xi + 1, yi), vec2<i32>(0), hi), 0).rgb;
    let c = textureLoad(t, clamp(vec2<i32>(xi, yi + 1), vec2<i32>(0), hi), 0).rgb;
    let e = textureLoad(t, clamp(vec2<i32>(xi + 1, yi + 1), vec2<i32>(0), hi), 0).rgb;
    let top = a + (b - a) * fx;
    let bot = c + (e - c) * fx;
    return top + (bot - top) * fy;
}

fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = pos.xy;
    if px.x < C.clip.x || px.y < C.clip.y || px.x >= C.clip.z || px.y >= C.clip.w {
        discard;
    }
    if px.x < C.dest.x || px.y < C.dest.y || px.x >= C.dest.z || px.y >= C.dest.w {
        discard;
    }
    let g = vec2<i32>(floor(px)) - vec2<i32>(C.grid.xy);
    if g.x < 0 || g.y < 0 || g.x >= i32(C.grid.z) || g.y >= i32(C.grid.w) {
        discard;
    }
    let c = textureLoad(scene_px, g, 0).rgb;
    let n = u32(C.post2.y);
    var b = vec3<f32>(0.0);
    if n > 0u {
        let gf = vec2<f32>(g);
        var acc = level(bloom0, gf);
        if n > 1u { acc += level(bloom1, gf); }
        if n > 2u { acc += level(bloom2, gf); }
        if n > 3u { acc += level(bloom3, gf); }
        if n > 4u { acc += level(bloom4, gf); }
        b = acc * (1.0 / f32(n));
    }
    // post::finish
    var v = c * C.post.x + b * C.post.y;
    if C.post.w > 0.5 {
        v = aces(v);
    } else {
        v = clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if C.post2.x != 1.0 {
        let luma = 0.2126 * v.x + 0.7152 * v.y + 0.0722 * v.z;
        v = vec3<f32>(luma) + (v - vec3<f32>(luma)) * C.post2.x;
    }
    return vec4<f32>(clamp(v * C.tint.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
