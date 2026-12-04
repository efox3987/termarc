// Triangle meshes (termarc-mesh): an instanced, depth-tested pass into an offscreen target
// per scene, then a composite into the frame. The shading and texel rules are the CPU
// rasterizer's (termarc_mesh::raster), so the two can be compared.

struct Globals {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // direction to the sun (xyz)
    to_sun: vec4<f32>,
    // sun colour × intensity (rgb), fog density (w)
    sun: vec4<f32>,
    ambient: vec4<f32>,
    fog: vec4<f32>,
};

@group(0) @binding(0) var<uniform> G: Globals;
@group(1) @binding(0) var tex: texture_2d<f32>;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // instance: model matrix columns, normal matrix columns, linear base colour, flags
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
    @location(7) n0: vec4<f32>,
    @location(8) n1: vec4<f32>,
    @location(9) n2: vec4<f32>,
    @location(10) color: vec4<f32>,
    // x: unlit, y: textured
    @location(11) flags: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) flags: vec4<f32>,
};

@vertex
fn vs_mesh(v: VsIn) -> VsOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let nm = mat3x3<f32>(v.n0.xyz, v.n1.xyz, v.n2.xyz);
    let world = model * vec4<f32>(v.pos, 1.0);
    var o: VsOut;
    o.clip = G.view_proj * world;
    o.world = world.xyz;
    o.normal = nm * v.normal;
    o.uv = v.uv;
    o.color = v.color;
    o.flags = v.flags;
    return o;
}

// The texel for a uv with repeat wrapping: termarc_mesh::texel_coords.
fn texel(uv: vec2<f32>, size: vec2<u32>) -> vec2<i32> {
    let t = uv - floor(uv);
    let n = vec2<f32>(size);
    let c = min(vec2<u32>(t * n), size - vec2<u32>(1u));
    return vec2<i32>(c);
}

@fragment
fn fs_mesh(i: VsOut) -> @location(0) vec4<f32> {
    var albedo = i.color.rgb;
    if i.flags.y > 0.5 {
        let s = textureLoad(tex, texel(i.uv, textureDimensions(tex)), 0);
        if s.a < 0.5 {
            discard;
        }
        albedo = albedo * s.rgb;
    }
    if i.flags.x > 0.5 {
        return vec4<f32>(albedo, 1.0);
    }
    let n = normalize(i.normal);
    let d = max(dot(n, G.to_sun.xyz), 0.0);
    let lit = albedo * (G.ambient.rgb + G.sun.rgb * d);
    let dist = length(i.world - G.eye.xyz);
    let f = 1.0 - exp(-G.sun.w * dist);
    return vec4<f32>(mix(lit, G.fog.rgb, f), 1.0);
}
