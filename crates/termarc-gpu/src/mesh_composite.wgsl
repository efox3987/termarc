// Copy a mesh scene's offscreen pixels into the frame (see mesh.wgsl).

struct Comp {
    // the scene's pixel grid origin (x0, y0) and size (w, h) in target pixels
    grid: vec4<f32>,
    clip: vec4<f32>,
    // the destination box (min.xy, max.xy): pixel centres inside it are covered
    dest: vec4<f32>,
};

@group(0) @binding(0) var<uniform> C: Comp;
@group(0) @binding(1) var scene_px: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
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
    return vec4<f32>(min(c, vec3<f32>(1.0)), 1.0);
}
