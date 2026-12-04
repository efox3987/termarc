// The sun's shadow maps: depth only, both faces (termarc_mesh::raster::depth_map).
// mesh_skin.wgsl is prepended.

struct Light {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> L: Light;

struct VsIn {
    @builtin(instance_index) instance: u32,
    @location(0) pos: vec3<f32>,
    @location(5) joints: vec4<u32>,
    @location(6) weights: vec4<f32>,
};

@vertex
fn vs_shadow(v: VsIn) -> @builtin(position) vec4<f32> {
    let inst = instances[v.instance];
    var pos = vec4<f32>(v.pos, 1.0);
    if inst.skin.y != 0u {
        pos = skin_matrix(inst.skin, v.joints, v.weights) * pos;
    }
    return L.view_proj * (inst.model * vec4<f32>(pos.xyz, 1.0));
}
