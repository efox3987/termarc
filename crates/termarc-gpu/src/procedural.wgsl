// Procedural glyphs: a line-by-line port of procedural.rs (keep them in step; the tests
// require identical coverage counts). Coordinates are in 1/8-pixel units.

var<private> BOX: array<u32, 128> = array<u32, 128>(0x0044u,0x0088u,0x0011u,0x0022u,0x0344u,0x0388u,0x0311u,0x0322u,0x0444u,0x0488u,0x0411u,0x0422u,0x0014u,0x0018u,0x0024u,0x0028u,0x0050u,0x0090u,0x0060u,0x00a0u,0x0005u,0x0009u,0x0006u,0x000au,0x0041u,0x0081u,0x0042u,0x0082u,0x0015u,0x0019u,0x0016u,0x0025u,0x0026u,0x001au,0x0029u,0x002au,0x0051u,0x0091u,0x0052u,0x0061u,0x0062u,0x0092u,0x00a1u,0x00a2u,0x0054u,0x0094u,0x0058u,0x0098u,0x0064u,0x00a4u,0x0068u,0x00a8u,0x0045u,0x0085u,0x0049u,0x0089u,0x0046u,0x0086u,0x004au,0x008au,0x0055u,0x0095u,0x0059u,0x0099u,0x0056u,0x0065u,0x0066u,0x0096u,0x005au,0x00a5u,0x0069u,0x009au,0x00a9u,0x00a6u,0x006au,0x00aau,0x0244u,0x0288u,0x0211u,0x0222u,0x00ccu,0x0033u,0x001cu,0x0034u,0x003cu,0x00d0u,0x0070u,0x00f0u,0x000du,0x0007u,0x000fu,0x00c1u,0x0043u,0x00c3u,0x001du,0x0037u,0x003fu,0x00d1u,0x0073u,0x00f3u,0x00dcu,0x0074u,0x00fcu,0x00cdu,0x0047u,0x00cfu,0x00ddu,0x0077u,0x00ffu,0x0814u,0x0850u,0x0841u,0x0805u,0x1000u,0x2000u,0x3000u,0x0040u,0x0001u,0x0004u,0x0010u,0x0080u,0x0002u,0x0008u,0x0020u,0x0048u,0x0021u,0x0084u,0x0012u);
var<private> QUADS: array<u32, 10> = array<u32, 10>(4u, 8u, 1u, 13u, 9u, 7u, 11u, 2u, 6u, 14u);

struct Geom {
    w: i32,
    h: i32,
    w8: i32,
    h8: i32,
    t1: i32,
};

fn isqrt(v: i32) -> i32 {
    var r = i32(sqrt(f32(v)));
    while r * r > v {
        r -= 1;
    }
    while (r + 1) * (r + 1) <= v {
        r += 1;
    }
    return r;
}

fn eighth(len: i32, k: i32) -> i32 {
    return 8 * ((len * k + 4) / 8);
}

fn band(g: Geom, len: i32, weight: u32) -> vec2<i32> {
    let t = g.t1 * i32(weight);
    let s = (len - t) / 2;
    return vec2<i32>(8 * s, 8 * (s + t));
}

fn inside(v: i32, b: vec2<i32>) -> bool {
    return v >= b.x && v < b.y;
}

fn blocks(cp: u32, g: Geom, x: i32, y: i32) -> bool {
    if cp == 0x2580u {
        return y < eighth(g.h, 4);
    }
    if cp >= 0x2581u && cp <= 0x2587u {
        return y >= eighth(g.h, 8 - i32(cp - 0x2580u));
    }
    if cp == 0x2588u {
        return true;
    }
    if cp >= 0x2589u && cp <= 0x258fu {
        return x < eighth(g.w, i32(0x2590u - cp));
    }
    if cp == 0x2590u {
        return x >= eighth(g.w, 4);
    }
    if cp == 0x2594u {
        return y < eighth(g.h, 1);
    }
    if cp == 0x2595u {
        return x >= eighth(g.w, 7);
    }
    if cp >= 0x2596u && cp <= 0x259fu {
        let mask = QUADS[cp - 0x2596u];
        let left = x < eighth(g.w, 4);
        let up = y < eighth(g.h, 4);
        var bit = 8u;
        if up && left {
            bit = 1u;
        } else if up {
            bit = 2u;
        } else if left {
            bit = 4u;
        }
        return (mask & bit) != 0u;
    }
    return false;
}

fn dashed(along: i32, len: i32, n: i32) -> bool {
    let k = min(along * n / (8 * len), n - 1);
    let end = 8 * ((2 * (k + 1) * len + n) / (2 * n));
    let gap = max(len / (2 * n), 1);
    return along < end - 8 * gap;
}

fn arc(right: bool, down: bool, g: Geom, x: i32, y: i32) -> bool {
    let hb = band(g, g.h, 1u);
    let vb = band(g, g.w, 1u);
    let cx = (vb.x + vb.y) / 2;
    let cy = (hb.x + hb.y) / 2;
    let room_x = select(cx, g.w8 - cx, right);
    let room_y = select(cy, g.h8 - cy, down);
    let r = max(min(room_x, room_y) - 8, 8);
    let sx = select(-1, 1, right);
    let sy = select(-1, 1, down);
    let ax = cx + sx * r;
    let ay = cy + sy * r;
    let beyond_x = (x - ax) * sx > 0;
    let beyond_y = (y - ay) * sy > 0;
    if beyond_x || beyond_y {
        return (beyond_x && !beyond_y && inside(y, hb)) || (beyond_y && !beyond_x && inside(x, vb));
    }
    let half = 4 * g.t1;
    let dx = x - ax;
    let dy = y - ay;
    let d2 = dx * dx + dy * dy;
    let lo = max(r - half, 0);
    return d2 >= lo * lo && d2 <= (r + half) * (r + half);
}

fn box_drawing(e: u32, g: Geom, x: i32, y: i32) -> bool {
    let diag = (e >> 12u) & 3u;
    if diag != 0u {
        let k = 4 * g.t1 * isqrt(g.w8 * g.w8 + g.h8 * g.h8);
        let a = abs(x * g.h8 + g.w8 * y - g.w8 * g.h8) <= k;
        let b = abs(x * g.h8 - g.w8 * y) <= k;
        return ((diag & 1u) != 0u && a) || ((diag & 2u) != 0u && b);
    }
    let up = e & 3u;
    let right = (e >> 2u) & 3u;
    let down = (e >> 4u) & 3u;
    let left = (e >> 6u) & 3u;
    let dash = i32((e >> 8u) & 7u);
    if dash != 0 {
        if left != 0u {
            return inside(y, band(g, g.h, left)) && dashed(x, g.w, dash);
        }
        return inside(x, band(g, g.w, up)) && dashed(y, g.h, dash);
    }
    if ((e >> 11u) & 1u) != 0u {
        return arc(right != 0u, down != 0u, g, x, y);
    }
    let hmax = max(left, right);
    let vmax = max(up, down);
    let hext = band(g, g.h, max(hmax, 1u));
    let vext = band(g, g.w, max(vmax, 1u));
    var hit = false;
    if (up == 1u || up == 2u) && inside(x, band(g, g.w, up)) {
        var end = hext.y;
        if hmax == 3u && down == 0u {
            end = hext.x + 8 * g.t1;
        }
        hit = hit || y < end;
    }
    if (down == 1u || down == 2u) && inside(x, band(g, g.w, down)) {
        var start = hext.x;
        if hmax == 3u && up == 0u {
            start = hext.x + 16 * g.t1;
        }
        hit = hit || y >= start;
    }
    if (left == 1u || left == 2u) && inside(y, band(g, g.h, left)) {
        var end = vext.y;
        if vmax == 3u && right == 0u {
            end = vext.x + 8 * g.t1;
        }
        hit = hit || x < end;
    }
    if (right == 1u || right == 2u) && inside(y, band(g, g.h, right)) {
        var start = vext.x;
        if vmax == 3u && left == 0u {
            start = vext.x + 16 * g.t1;
        }
        hit = hit || x >= start;
    }
    if hit {
        return true;
    }
    var in_band = false;
    var channel = false;
    let t8 = 8 * g.t1;
    if up == 3u {
        let b = band(g, g.w, 3u);
        in_band = in_band || (inside(x, b) && y < hext.y);
        var end = hext.x;
        if hmax == 0u {
            end = hext.y;
        } else if hmax == 3u {
            end = hext.x + 2 * t8;
        }
        channel = channel || (inside(x, vec2<i32>(b.x + t8, b.x + 2 * t8)) && y < end);
    }
    if down == 3u {
        let b = band(g, g.w, 3u);
        in_band = in_band || (inside(x, b) && y >= hext.x);
        var start = hext.y;
        if hmax == 0u {
            start = hext.x;
        } else if hmax == 3u {
            start = hext.x + t8;
        }
        channel = channel || (inside(x, vec2<i32>(b.x + t8, b.x + 2 * t8)) && y >= start);
    }
    if left == 3u {
        let b = band(g, g.h, 3u);
        in_band = in_band || (inside(y, b) && x < vext.y);
        var end = vext.x;
        if vmax == 0u {
            end = vext.y;
        } else if vmax == 3u {
            end = vext.x + 2 * t8;
        }
        channel = channel || (inside(y, vec2<i32>(b.x + t8, b.x + 2 * t8)) && x < end);
    }
    if right == 3u {
        let b = band(g, g.h, 3u);
        in_band = in_band || (inside(y, b) && x >= vext.x);
        var start = vext.y;
        if vmax == 0u {
            start = vext.x;
        } else if vmax == 3u {
            start = vext.x + t8;
        }
        channel = channel || (inside(y, vec2<i32>(b.x + t8, b.x + 2 * t8)) && x >= start);
    }
    return in_band && !channel;
}

fn braille(bits: u32, g: Geom, x: i32, y: i32) -> bool {
    let col = select(0, 1, x >= eighth(g.w, 4));
    var row = 3;
    if y < eighth(g.h, 2) {
        row = 0;
    } else if y < eighth(g.h, 4) {
        row = 1;
    } else if y < eighth(g.h, 6) {
        row = 2;
    }
    var bit = 6 + col;
    if row < 3 {
        bit = col * 3 + row;
    }
    if (bits & (1u << u32(bit))) == 0u {
        return false;
    }
    let cx = g.w8 * (2 * col + 1) / 4;
    let cy = g.h8 * (2 * row + 1) / 8;
    let r = max(g.w8 * 9 / 50, 4);
    let dx = x - cx;
    let dy = y - cy;
    return dx * dx + dy * dy <= r * r;
}

fn heart(g: Geom, x: i32, y: i32) -> bool {
    let s = min(g.w8, g.h8) * 7 / 8;
    let u = x - (g.w8 - s) / 2;
    let v = y - (g.h8 - s) / 2;
    let r = s / 4;
    let cy = s * 8 / 25;
    let d1x = u - s * 7 / 25;
    let d2x = u - s * 18 / 25;
    let dy = v - cy;
    if d1x * d1x + dy * dy <= r * r || d2x * d2x + dy * dy <= r * r {
        return true;
    }
    let top = cy;
    let bottom = s * 92 / 100;
    let halfw = s * 46 / 100;
    return v >= top && v <= bottom && abs(2 * u - s) * (bottom - top) <= 2 * halfw * (bottom - v);
}

fn proc_hit(cp: u32, g: Geom, x: i32, y: i32) -> bool {
    if cp >= 0x2500u && cp <= 0x257fu {
        return box_drawing(BOX[cp - 0x2500u], g, x, y);
    }
    if cp >= 0x2580u && cp <= 0x259fu {
        return blocks(cp, g, x, y);
    }
    if cp >= 0x2800u && cp <= 0x28ffu {
        return braille(cp - 0x2800u, g, x, y);
    }
    if cp == 0x2665u {
        return heart(g, x, y);
    }
    return false;
}

// Coverage of pixel (lx, ly) of a w×h cell showing cp, as a count of 16.
fn proc_coverage(cp: u32, w: u32, h: u32, lx: u32, ly: u32) -> u32 {
    if cp == 0x2591u {
        return 4u;
    }
    if cp == 0x2592u {
        return 8u;
    }
    if cp == 0x2593u {
        return 12u;
    }
    let wi = i32(w);
    let hi = i32(h);
    let g = Geom(wi, hi, 8 * wi, 8 * hi, max((min(wi, hi) + 4) / 8, 1));
    var n = 0u;
    for (var sy = 0; sy < 4; sy += 1) {
        for (var sx = 0; sx < 4; sx += 1) {
            let x = i32(lx) * 8 + 2 * sx + 1;
            let y = i32(ly) * 8 + 2 * sy + 1;
            if proc_hit(cp, g, x, y) {
                n += 1u;
            }
        }
    }
    return n;
}
