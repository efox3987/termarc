// Images: one quad per draw, sampled nearest (integer texel loads, exactly reproducible on
// the CPU) or bilinear. Textures hold straight-alpha sRGB; output is premultiplied.

struct Inst {
    // destination in layer units: min.xy, max.xy
    dest: vec4<f32>,
    // units -> pixels: scale.xy, offset.zw
    xf: vec4<f32>,
    // clip rect in pixels
    clip: vec4<f32>,
    // source region in texels: x, y, w, h
    src: vec4<f32>,
    // texture size, linear flag, alpha
    tex: vec4<f32>,
};

struct Target {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> target_: Target;
@group(0) @binding(1) var<storage, read> insts: array<Inst>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(1) @binding(0) var image: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) unit: vec2<f32>,
    @location(1) @interpolate(flat) index: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> VsOut {
    let d = insts[i];
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let unit = mix(d.dest.xy, d.dest.zw, corners[v]);
    let px = unit * d.xf.xy + d.xf.zw;
    var out: VsOut;
    out.pos = vec4<f32>(px.x / target_.size.x * 2.0 - 1.0, 1.0 - px.y / target_.size.y * 2.0, 0.0, 1.0);
    out.unit = unit;
    out.index = i;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let d = insts[in.index];
    let px = in.pos.xy;
    if px.x < d.clip.x || px.y < d.clip.y || px.x >= d.clip.z || px.y >= d.clip.w {
        discard;
    }
    // from the exact pixel centre (not the interpolated position) so texel choices match
    // the CPU reference even when a centre lands exactly on a texel boundary
    let unit = (px - d.xf.zw) / d.xf.xy;
    let f = (unit - d.dest.xy) / (d.dest.zw - d.dest.xy);
    if f.x < 0.0 || f.y < 0.0 || f.x >= 1.0 || f.y >= 1.0 {
        discard;
    }
    let texel = d.src.xy + f * d.src.zw;
    var c: vec4<f32>;
    if d.tex.z > 0.5 {
        c = textureSampleLevel(image, linear_sampler, texel / d.tex.xy, 0.0);
    } else {
        let t = clamp(vec2<i32>(floor(texel)), vec2<i32>(0), vec2<i32>(d.tex.xy) - vec2<i32>(1));
        c = textureLoad(image, t, 0);
    }
    let a = c.a * d.tex.w;
    if a <= 0.0 {
        discard;
    }
    return vec4<f32>(c.rgb * a, a);
}
