// One bloom level (termarc_mesh::post::bloom_chain): a 2×2 box of the level above, with the
// bright pass applied when reading the scene itself.

struct Down {
    // x: 1 when reading the scene, y: exposure, z: threshold
    info: vec4<f32>,
};

@group(0) @binding(0) var<uniform> D: Down;
@group(0) @binding(1) var src: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_down(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(floor(pos.xy));
    let hi = vec2<i32>(textureDimensions(src)) - vec2<i32>(1);
    var acc = vec3<f32>(0.0);
    let offs = array<vec2<i32>, 4>(vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1));
    for (var k = 0; k < 4; k++) {
        let s = min(p * 2 + offs[k], hi);
        var c = textureLoad(src, s, 0).rgb;
        if D.info.x > 0.5 {
            c = max(c * D.info.y - vec3<f32>(D.info.z), vec3<f32>(0.0));
        }
        acc += c;
    }
    return vec4<f32>(acc * 0.25, 1.0);
}
