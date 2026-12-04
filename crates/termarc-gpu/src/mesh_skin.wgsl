// Instances and skinning, shared by the scene and shadow passes (prepended to both).
// termarc_mesh::skin_matrix: the joints' matrices blended by weight, then applied to the
// vertex; joints past the pose's end count as identity.

struct Inst {
    model: mat4x4<f32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    // linear base colour
    color: vec4<f32>,
    // unlit, base texture, normal map, ARM map
    flags: vec4<f32>,
    // roughness, metalness
    pbr: vec4<f32>,
    // emitted light (linear × strength)
    emissive: vec4<f32>,
    // first matrix, source (0 rigid, 1 pose, 2 baked), joints
    skin: vec4<u32>,
};

@group(3) @binding(0) var<storage, read> instances: array<Inst>;
@group(3) @binding(1) var<storage, read> poses: array<mat4x4<f32>>;
@group(3) @binding(2) var<storage, read> baked: array<mat4x4<f32>>;

fn joint_matrix(skin: vec4<u32>, j: u32) -> mat4x4<f32> {
    if j >= skin.z {
        return mat4x4<f32>(
            vec4<f32>(1.0, 0.0, 0.0, 0.0),
            vec4<f32>(0.0, 1.0, 0.0, 0.0),
            vec4<f32>(0.0, 0.0, 1.0, 0.0),
            vec4<f32>(0.0, 0.0, 0.0, 1.0),
        );
    }
    if skin.y == 1u {
        return poses[skin.x + j];
    }
    return baked[skin.x + j];
}

fn skin_matrix(skin: vec4<u32>, joints: vec4<u32>, weights: vec4<f32>) -> mat4x4<f32> {
    var c0 = vec4<f32>(0.0);
    var c1 = vec4<f32>(0.0);
    var c2 = vec4<f32>(0.0);
    var c3 = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let w = weights[k];
        if w == 0.0 {
            continue;
        }
        let m = joint_matrix(skin, joints[k]);
        c0 = c0 + m[0] * w;
        c1 = c1 + m[1] * w;
        c2 = c2 + m[2] * w;
        c3 = c3 + m[3] * w;
    }
    return mat4x4<f32>(c0, c1, c2, c3);
}
