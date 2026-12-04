// The sun's shadow maps: depth only, both faces (termarc_mesh::raster::depth_map).

struct Light {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> L: Light;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
};

@vertex
fn vs_shadow(v: VsIn) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    return L.view_proj * (model * vec4<f32>(v.pos, 1.0));
}
