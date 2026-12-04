// Shapes and points: one instanced quad per primitive, covering its bounds; the fragment
// shader evaluates the primitive's signed distance (the same functions as
// termarc_render::Shape::sdf) and turns it into anti-aliased coverage. Colours are written
// premultiplied.

struct Prim {
    // quad bounds in layer units: min.xy, max.xy
    bounds: vec4<f32>,
    // units -> pixels: scale.xy, offset.zw
    xf: vec4<f32>,
    // clip rect in pixels: min.xy, max.xy
    clip: vec4<f32>,
    a: vec4<f32>,
    b: vec4<f32>,
    // sRGB colour, alpha 0..1
    color: vec4<f32>,
    kind: u32,
    vstart: u32,
    vcount: u32,
    flags: u32,
};

struct Target {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> target_: Target;
@group(0) @binding(1) var<storage, read> prims: array<Prim>;
@group(0) @binding(2) var<storage, read> verts: array<vec2<f32>>;

const KIND_CAPSULE: u32 = 0u;
const KIND_SQUARE_LINE: u32 = 1u;
const KIND_RING: u32 = 2u;
const KIND_RECT: u32 = 3u;
const KIND_POLYLINE: u32 = 4u;
const KIND_POLYGON: u32 = 5u;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) unit: vec2<f32>,
    @location(1) @interpolate(flat) index: u32,
    @location(2) @interpolate(flat) color: vec4<f32>,
};

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@vertex
fn vs_main(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> VsOut {
    let p = prims[i];
    // two triangles: (0,0) (1,0) (0,1) / (0,1) (1,0) (1,1)
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let t = corners[v];
    let unit = mix(p.bounds.xy, p.bounds.zw, t);
    let px = unit * p.xf.xy + p.xf.zw;
    let ndc = vec2<f32>(px.x / target_.size.x * 2.0 - 1.0, 1.0 - px.y / target_.size.y * 2.0);
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.unit = unit;
    out.index = i;
    out.color = vec4<f32>(
        srgb_to_linear(p.color.r),
        srgb_to_linear(p.color.g),
        srgb_to_linear(p.color.b),
        p.color.a,
    );
    return out;
}

fn segment_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    let len2 = dot(ab, ab);
    var t = 0.0;
    if len2 > 0.0 {
        t = clamp(dot(p - a, ab) / len2, 0.0, 1.0);
    }
    return distance(p, a + ab * t);
}

fn rounded_box(p: vec2<f32>, half: vec2<f32>, r_in: f32) -> f32 {
    let r = max(min(min(r_in, half.x), half.y), 0.0);
    let q = vec2<f32>(abs(p.x) - half.x + r, abs(p.y) - half.y + r);
    let outside = length(max(q, vec2<f32>(0.0)));
    return outside + min(max(q.x, q.y), 0.0) - r;
}

fn polygon_sdf(p: vec2<f32>, start: u32, n: u32) -> f32 {
    if n == 0u {
        return 1e30;
    }
    let first = verts[start] - p;
    var d = dot(first, first);
    var inside = false;
    var j = n - 1u;
    for (var i = 0u; i < n; i += 1u) {
        let a = verts[start + i];
        let b = verts[start + j];
        let e = b - a;
        let w = p - a;
        let len2 = dot(e, e);
        var t = 0.0;
        if len2 > 0.0 {
            t = clamp(dot(w, e) / len2, 0.0, 1.0);
        }
        let q = w - e * t;
        d = min(d, dot(q, q));
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) {
            inside = !inside;
        }
        j = i;
    }
    let s = sqrt(d);
    return select(s, -s, inside);
}

fn prim_sdf(pr: Prim, p: vec2<f32>) -> f32 {
    switch pr.kind {
        case 0u: {
            return segment_distance(p, pr.a.xy, pr.a.zw) - pr.b.x;
        }
        case 1u: {
            let d = pr.a.zw - pr.a.xy;
            let len = length(d);
            var dir = vec2<f32>(1.0, 0.0);
            if len > 0.0 {
                dir = d / len;
            }
            let rel = p - (pr.a.xy + pr.a.zw) / 2.0;
            let local = vec2<f32>(dot(rel, dir), dot(rel, vec2<f32>(-dir.y, dir.x)));
            return rounded_box(local, vec2<f32>(len / 2.0 + pr.b.x, pr.b.x), 0.0);
        }
        case 2u: {
            return abs(distance(p, pr.a.xy) - pr.b.x) - pr.b.y;
        }
        case 3u: {
            let c = (pr.a.xy + pr.a.zw) / 2.0;
            let half = abs(pr.a.zw - pr.a.xy) / 2.0;
            let d = rounded_box(p - c, half, pr.b.x);
            if pr.b.y > 0.0 {
                return abs(d + pr.b.y / 2.0) - pr.b.y / 2.0;
            }
            return d;
        }
        case 4u: {
            var d = 1e30;
            if pr.vcount == 1u {
                d = distance(p, verts[pr.vstart]);
            }
            for (var i = 0u; i + 1u < pr.vcount; i += 1u) {
                d = min(d, segment_distance(p, verts[pr.vstart + i], verts[pr.vstart + i + 1u]));
            }
            if (pr.flags & 1u) != 0u && pr.vcount > 2u {
                d = min(d, segment_distance(p, verts[pr.vstart + pr.vcount - 1u], verts[pr.vstart]));
            }
            return d - pr.b.x;
        }
        default: {
            return polygon_sdf(p, pr.vstart, pr.vcount);
        }
    }
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let pr = prims[in.index];
    let px = in.pos.xy;
    if px.x < pr.clip.x || px.y < pr.clip.y || px.x >= pr.clip.z || px.y >= pr.clip.w {
        discard;
    }
    // anti-aliasing width: one pixel, in layer units
    let aa = 0.5 * (1.0 / pr.xf.x + 1.0 / pr.xf.y);
    // from the exact pixel centre, as the CPU reference does
    let unit = (px - pr.xf.zw) / pr.xf.xy;
    let d = prim_sdf(pr, unit);
    let cov = clamp(0.5 - d / aa, 0.0, 1.0) * in.color.a;
    if cov <= 0.0 {
        discard;
    }
    return vec4<f32>(in.color.rgb * cov, cov);
}
