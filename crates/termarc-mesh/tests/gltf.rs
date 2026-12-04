//! glTF loading: a skinned, animated, textured figure written as a real (y-up) GLB and
//! loaded back must deform exactly like the original; external buffers, data URIs,
//! strips, missing normals and broken files are handled.
#![allow(missing_docs)]

use std::f32::consts::FRAC_PI_2;
use std::fmt::Write as _;

use proptest::prelude::*;
use termarc_mesh::anim::{Interp, Values};
use termarc_mesh::assets::{Assets, Kind, Load};
use termarc_mesh::model::Model;
use termarc_mesh::{Mat4, Quat, Skinning, Vec3, rig, skin_matrix};

/// A glTF document under construction: JSON pieces and one binary buffer.
#[derive(Default)]
struct Doc {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Doc {
    fn push(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let off = self.bin.len();
        self.bin.extend_from_slice(bytes);
        self.views.push(format!(
            r#"{{"buffer":0,"byteOffset":{off},"byteLength":{}}}"#,
            bytes.len()
        ));
        self.views.len() - 1
    }

    fn f32s(&mut self, data: &[f32], ty: &str, n: usize, minmax: bool) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.push(&bytes);
        let count = data.len() / n;
        let mut mm = String::new();
        if minmax {
            let lo: Vec<String> = (0..n)
                .map(|k| {
                    (0..count)
                        .map(|i| data[i * n + k])
                        .fold(f32::INFINITY, f32::min)
                        .to_string()
                })
                .collect();
            let hi: Vec<String> = (0..n)
                .map(|k| {
                    (0..count)
                        .map(|i| data[i * n + k])
                        .fold(f32::NEG_INFINITY, f32::max)
                        .to_string()
                })
                .collect();
            mm = format!(r#","min":[{}],"max":[{}]"#, lo.join(","), hi.join(","));
        }
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":5126,"count":{count},"type":"{ty}"{mm}}}"#
        ));
        self.accessors.len() - 1
    }

    fn u16s(&mut self, data: &[u16], ty: &str, n: usize) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.push(&bytes);
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":5123,"count":{},"type":"{ty}"}}"#,
            data.len() / n
        ));
        self.accessors.len() - 1
    }

    fn u32s(&mut self, data: &[u32]) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.push(&bytes);
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":5125,"count":{},"type":"SCALAR"}}"#,
            data.len()
        ));
        self.accessors.len() - 1
    }
}

/// z-up → y-up: the inverse of the loader's quarter turn.
fn to_y_up() -> Quat {
    Quat::from_axis_angle(Vec3::X, -FRAC_PI_2)
}

fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            img.put_pixel(x, y, image::Rgba(f(x, y)));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The stand-in figure as glTF JSON + binary: a root node turning it y-up, its skeleton
/// listed children-first (so the loader must reorder), its walk clip, a cubic and a step
/// channel, and a textured, emissive box.
fn figure_gltf(uri: Option<&str>) -> (String, Vec<u8>) {
    let h = rig::humanoid();
    let r = to_y_up();
    let rm = Mat4::rotation(r);
    let mut d = Doc::default();
    let m = &h.mesh;
    let pos: Vec<f32> = m
        .vertices
        .iter()
        .flat_map(|v| r.rotate(v.pos).to_array())
        .collect();
    let nrm: Vec<f32> = m
        .vertices
        .iter()
        .flat_map(|v| r.rotate(v.normal).to_array())
        .collect();
    let uv: Vec<f32> = m.vertices.iter().flat_map(|v| v.uv).collect();
    let n = h.skeleton.len();
    // joints listed in reverse (children first): skin index k is skeleton joint n-1-k
    let order: Vec<usize> = (0..n).rev().collect();
    let slot = |j: usize| (n - 1 - j) as u16;
    let joints: Vec<u16> = m
        .joints
        .iter()
        .flat_map(|j| j.map(|x| slot(x as usize)))
        .collect();
    let weights: Vec<f32> = m.weights.iter().flat_map(|w| *w).collect();
    let a_pos = d.f32s(&pos, "VEC3", 3, true);
    let a_nrm = d.f32s(&nrm, "VEC3", 3, false);
    let a_uv = d.f32s(&uv, "VEC2", 2, false);
    let a_j = d.u16s(&joints, "VEC4", 4);
    let a_w = d.f32s(&weights, "VEC4", 4, false);
    let a_i = d.u32s(&m.indices);
    let ibm: Vec<f32> = order
        .iter()
        .flat_map(|&j| (h.skeleton.joints[j].inverse_bind * rm.inverse()).to_cols_array())
        .collect();
    let a_ibm = d.f32s(&ibm, "MAT4", 16, false);
    // nodes: 0 root (y-up turn), 1 the mesh, 2.. joints (node 2 + k = skin slot k)
    let mut nodes = vec![
        format!(
            r#"{{"name":"root","rotation":[{},{},{},{}],"children":[1,{},{}]}}"#,
            r.x,
            r.y,
            r.z,
            r.w,
            2 + slot(0),
            2 + order.len()
        ),
        r#"{"name":"body","mesh":0,"skin":0}"#.to_string(),
    ];
    for &j in &order {
        let jt = &h.skeleton.joints[j];
        let kids: Vec<String> = (0..n)
            .filter(|&c| h.skeleton.joints[c].parent == Some(j))
            .map(|c| (2 + slot(c) as usize).to_string())
            .collect();
        let children = if kids.is_empty() {
            String::new()
        } else {
            format!(r#","children":[{}]"#, kids.join(","))
        };
        let t = jt.rest.t;
        let q = jt.rest.r;
        nodes.push(format!(
            r#"{{"name":"{}","translation":[{},{},{}],"rotation":[{},{},{},{}]{children}}}"#,
            jt.name, t.x, t.y, t.z, q.x, q.y, q.z, q.w
        ));
    }
    // a static box with a texture, beside the figure (node 2 + n)
    let cube = termarc_mesh::prims::cube();
    let cp: Vec<f32> = cube
        .vertices
        .iter()
        .flat_map(|v| v.pos.to_array())
        .collect();
    let cn: Vec<f32> = cube
        .vertices
        .iter()
        .flat_map(|v| v.normal.to_array())
        .collect();
    let cu: Vec<f32> = cube.vertices.iter().flat_map(|v| v.uv).collect();
    let (b_p, b_n, b_u) = (
        d.f32s(&cp, "VEC3", 3, true),
        d.f32s(&cn, "VEC3", 3, false),
        d.f32s(&cu, "VEC2", 2, false),
    );
    let b_i = d.u32s(&cube.indices);
    nodes.push(r#"{"name":"crate","mesh":1,"translation":[2,0.5,0]}"#.to_string());
    let img = d.push(&png(4, 2, |x, _| {
        if x < 2 {
            [200, 40, 40, 255]
        } else {
            [40, 40, 200, 255]
        }
    }));
    // animation: the walk clip's channels (linear), plus a cubic and a step channel
    let walk = h.clip("walk").unwrap();
    let mut samplers = Vec::new();
    let mut channels = Vec::new();
    for c in &walk.channels {
        let input = d.f32s(&c.times, "SCALAR", 1, true);
        let (output, path) = match &c.values {
            Values::Rotation(q) => (
                d.f32s(
                    &q.iter()
                        .flat_map(|q| [q.x, q.y, q.z, q.w])
                        .collect::<Vec<_>>(),
                    "VEC4",
                    4,
                    false,
                ),
                "rotation",
            ),
            Values::Translation(t) => (
                d.f32s(
                    &t.iter().flat_map(|t| t.to_array()).collect::<Vec<_>>(),
                    "VEC3",
                    3,
                    false,
                ),
                "translation",
            ),
            Values::Scale(_) => continue,
        };
        samplers.push(format!(
            r#"{{"input":{input},"output":{output},"interpolation":"LINEAR"}}"#
        ));
        channels.push(format!(
            r#"{{"sampler":{},"target":{{"node":{},"path":"{path}"}}}}"#,
            samplers.len() - 1,
            2 + slot(c.joint) as usize
        ));
    }
    let times = d.f32s(&[0.0, 0.5, 1.0], "SCALAR", 1, true);
    // cubic scale on the head: in-tangent, value, out-tangent per key
    let cubic = d.f32s(
        &[
            0., 0., 0., 1., 1., 1., 0., 2., 0., 0., -2., 0., 1., 1.5, 1., 0., 0., 0., 0., 0., 0.,
            1., 1., 1., 0., 0., 0.,
        ],
        "VEC3",
        3,
        false,
    );
    samplers.push(format!(
        r#"{{"input":{times},"output":{cubic},"interpolation":"CUBICSPLINE"}}"#
    ));
    channels.push(format!(
        r#"{{"sampler":{},"target":{{"node":{},"path":"scale"}}}}"#,
        samplers.len() - 1,
        2 + slot(rig::joint::HEAD) as usize
    ));
    let step = d.f32s(
        &[0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0],
        "VEC3",
        3,
        false,
    );
    samplers.push(format!(
        r#"{{"input":{times},"output":{step},"interpolation":"STEP"}}"#
    ));
    channels.push(format!(
        r#"{{"sampler":{},"target":{{"node":{},"path":"translation"}}}}"#,
        samplers.len() - 1,
        2 + slot(rig::joint::NECK) as usize
    ));
    let mut json = String::new();
    let buffer = match uri {
        Some(u) => format!(r#"{{"byteLength":{},"uri":"{u}"}}"#, d.bin.len()),
        None => format!(r#"{{"byteLength":{}}}"#, d.bin.len()),
    };
    let joint_nodes: Vec<String> = (0..n).map(|k| (2 + k).to_string()).collect();
    write!(
        json,
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{nodes}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{a_pos},"NORMAL":{a_nrm},"TEXCOORD_0":{a_uv},"JOINTS_0":{a_j},"WEIGHTS_0":{a_w}}},"indices":{a_i},"material":0}}]}},
{{"primitives":[{{"attributes":{{"POSITION":{b_p},"NORMAL":{b_n},"TEXCOORD_0":{b_u}}},"indices":{b_i},"material":1}}]}}],
"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.25,0.125,1],"metallicFactor":0.0,"roughnessFactor":0.7}}}},
{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicFactor":0.2}},"emissiveFactor":[1,0.5,0]}}],
"textures":[{{"source":0}}],"images":[{{"bufferView":{img},"mimeType":"image/png"}}],
"skins":[{{"joints":[{}],"inverseBindMatrices":{a_ibm}}}],
"animations":[{{"name":"walk","samplers":[{}],"channels":[{}]}}],
"accessors":[{}],"bufferViews":[{}],"buffers":[{buffer}]}}"#,
        joint_nodes.join(","),
        samplers.join(","),
        channels.join(","),
        d.accessors.join(","),
        d.views.join(","),
        nodes = nodes.join(","),
    )
    .unwrap();
    (json, d.bin)
}

fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut j = json.as_bytes().to_vec();
    while !j.len().is_multiple_of(4) {
        j.push(b' ');
    }
    let mut b = bin.to_vec();
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
    let total = 12 + 8 + j.len() + 8 + b.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(j.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&j);
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&b);
    out
}

/// The skinned positions of a mesh in model space.
fn skinned(mesh: &termarc_mesh::Mesh, m: &[Mat4], at: Mat4) -> Vec<Vec3> {
    mesh.vertices
        .iter()
        .enumerate()
        .map(|(i, v)| {
            at.transform_point(
                skin_matrix(m, mesh.joints[i], mesh.weights[i]).transform_point(v.pos),
            )
        })
        .collect()
}

fn close(a: &[Vec3], b: &[Vec3], tol: f32) {
    assert_eq!(a.len(), b.len());
    let worst = a
        .iter()
        .zip(b)
        .map(|(x, y)| (*x - *y).length())
        .fold(0.0f32, f32::max);
    assert!(worst < tol, "worst vertex off by {worst}");
}

#[test]
fn a_skinned_animated_figure_round_trips_through_glb() {
    let (json, bin) = figure_gltf(None);
    let model = Model::from_bytes(&glb(&json, &bin), None).unwrap();
    let h = rig::humanoid();
    assert_eq!(model.parts.len(), 2);
    assert_eq!(model.skeletons.len(), 1);
    let skel = &model.skeletons[0];
    assert_eq!(skel.len(), h.skeleton.len());
    // reordered parents-first, names kept
    for (i, j) in skel.joints.iter().enumerate() {
        assert!(j.parent.is_none_or(|p| p < i));
    }
    assert_eq!(skel.joints[0].name, "hips");
    let body = model.parts.iter().find(|p| p.skin.is_some()).unwrap();
    let walk_loaded = model.clip("walk").unwrap();
    let walk = h.clip("walk").unwrap();
    for t in [0.0, 0.13, 0.5, 0.77, 1.0] {
        let want = skinned(
            &h.mesh,
            &walk.sample(&h.skeleton, t).skin(&h.skeleton),
            Mat4::IDENTITY,
        );
        let pose = walk_loaded.sample(skel, t);
        // the extra cubic/step channels move head and neck; compare without them
        let mut pose = pose;
        pose.local[skel.find("head").unwrap()].s = Vec3::ONE;
        pose.local[skel.find("neck").unwrap()].t = h.skeleton.joints[rig::joint::NECK].rest.t;
        let got = skinned(&body.mesh, &pose.skin(skel), body.transform);
        close(&got, &want, 2e-4);
    }
    // through instances: the model's transform, pose and parts
    let pose = Skinning::Pose(skel.rest_pose().skin(skel));
    let insts: Vec<_> = model
        .instances(Mat4::translation(Vec3::new(1.0, 0.0, 0.0)), &pose)
        .collect();
    assert_eq!(insts.len(), 2);
    assert!(insts.iter().any(|i| i.skin_matrices().is_some()));
}

#[test]
fn interpolation_modes_and_materials_load() {
    let (json, bin) = figure_gltf(None);
    let model = Model::from_bytes(&glb(&json, &bin), None).unwrap();
    let skel = &model.skeletons[0];
    let clip = model.clip("walk").unwrap();
    let head = skel.find("head").unwrap();
    let neck = skel.find("neck").unwrap();
    let cubic = clip.channels.iter().find(|c| c.joint == head).unwrap();
    assert_eq!(cubic.interp, Interp::Cubic); // the cubic key in the middle is 1.5 tall; halfway to it, the Hermite of value 1 with
    // out-tangent 2/s, and value 1.5 with in-tangent −2/s, over 0.5 s
    assert!((clip.sample(skel, 0.5).local[head].s.y - 1.5).abs() < 1e-5);
    let q = clip.sample(skel, 0.25).local[head].s.y;
    let f = 0.5f32;
    let want = 1.0 * (2.0 * f * f * f - 3.0 * f * f + 1.0)
        + 2.0 * 0.5 * (f * f * f - 2.0 * f * f + f)
        + 1.5 * (-2.0 * f * f * f + 3.0 * f * f)
        + -2.0 * 0.5 * (f * f * f - f * f);
    assert!((q - want).abs() < 1e-5, "{q} {want}");
    let step = clip.channels.iter().find(|c| c.joint == neck).unwrap();
    assert_eq!(step.interp, Interp::Step);
    assert_eq!(clip.sample(skel, 0.49).local[neck].t, Vec3::ZERO);
    assert_eq!(
        clip.sample(skel, 0.5).local[neck].t,
        Vec3::new(0.0, 0.1, 0.0)
    );
    // materials: linear factors to sRGB colour, an embedded PNG, emissive
    let body = model.parts.iter().find(|p| p.skin.is_some()).unwrap();
    assert_eq!(body.material.color, termarc_mesh::Color::rgb(188, 137, 99));
    assert!((body.material.roughness - 0.7).abs() < 1e-6);
    let crate_part = model.parts.iter().find(|p| p.name == "crate").unwrap();
    let tex = crate_part.material.texture.as_ref().unwrap();
    assert_eq!((tex.width, tex.height), (4, 2));
    assert_eq!(&tex.rgba[..4], &[200, 40, 40, 255]);
    assert!((crate_part.material.emissive_strength - 1.0).abs() < 1e-6); // the crate sits under the root node, whose turn cancels the loader's: its translation
    // comes through as written
    let c = crate_part.transform.transform_point(Vec3::ZERO);
    assert!((c - Vec3::new(2.0, 0.5, 0.0)).length() < 1e-5, "{c:?}");
}

#[test]
fn external_buffers_and_data_uris_load() {
    let dir = std::env::temp_dir().join(format!("termarc-gltf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (json, bin) = figure_gltf(Some("figure%20data.bin"));
    std::fs::write(dir.join("figure data.bin"), &bin).unwrap();
    std::fs::write(dir.join("figure.gltf"), &json).unwrap();
    let a = Model::load(dir.join("figure.gltf")).unwrap();
    assert_eq!(a.parts.len(), 2);
    // the same data inline as base64
    let b64 = {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in bin.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for k in 0..4 {
                if k <= c.len() {
                    s.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    };
    let (json, _) = figure_gltf(Some(&format!("data:application/octet-stream;base64,{b64}")));
    let b = Model::from_bytes(json.as_bytes(), None).unwrap();
    assert_eq!(b.parts[0].mesh.vertices, a.parts[0].mesh.vertices);
    // escaping the directory is refused
    let (json, _) = figure_gltf(Some("../secret.bin"));
    let e = Model::from_bytes(json.as_bytes(), Some(&dir)).unwrap_err();
    assert!(e.contains("beside"), "{e}");
    // the background loader: ready, failed, and the same handle twice
    let mut assets = Assets::new(&dir, 2);
    let h = assets.request("figure.gltf", Kind::Model);
    let missing = assets.request("nope.glb", Kind::Model);
    assert_eq!(assets.request("figure.gltf", Kind::Model), h);
    assert!(assets.wait(std::time::Duration::from_secs(20)));
    assert_eq!(assets.model(h).unwrap().parts.len(), 2);
    assert!(matches!(assets.get(missing), Load::Failed(e) if e.contains("nope.glb")));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn strips_unindexed_triangles_and_missing_normals_load() {
    let mut d = Doc::default();
    // a unit square as a 4-vertex strip, no indices, no normals
    let pos = [
        0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 1.0, 0.0, -1.0,
    ];
    let a = d.f32s(&pos, "VEC3", 3, true);
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{a}}},"mode":5}}]}}],"accessors":[{}],"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        d.accessors.join(","),
        d.views.join(","),
        d.bin.len()
    );
    let m = Model::from_bytes(&glb(&json, &d.bin), None).unwrap();
    let mesh = &m.parts[0].mesh;
    assert_eq!(mesh.triangles(), 2); // derived in the mesh's own (y-up) space: +y, which the part's transform turns to +z
    for v in &mesh.vertices {
        let n = m.parts[0].transform.transform_vector(v.normal);
        assert!((n - Vec3::Z).length() < 1e-5, "{n:?}");
    }
}

#[test]
fn broken_files_are_errors_not_panics() {
    let (json, bin) = figure_gltf(None);
    let good = glb(&json, &bin);
    assert!(
        Model::from_bytes(&good[..good.len() / 2], None).is_err(),
        "truncated"
    );
    assert!(Model::from_bytes(b"glTF\x02\0\0\0", None).is_err());
    assert!(Model::from_bytes(b"{not json", None).is_err());
    // an index past the end
    let mut d = Doc::default();
    let a = d.f32s(&[0.0; 9], "VEC3", 3, true);
    let i = d.u32s(&[0, 1, 7]);
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{a}}},"indices":{i}}}]}}],"accessors":[{}],"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        d.accessors.join(","),
        d.views.join(","),
        d.bin.len()
    );
    let e = Model::from_bytes(&glb(&json, &d.bin), None).unwrap_err();
    assert!(e.contains("index 7"), "{e}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Corrupting any byte of a valid GLB gives a model or an error, never a panic.
    #[test]
    fn corrupted_glbs_never_panic(at in 0usize..100_000, val in any::<u8>(), cut in 0usize..100_000) {
        static GOOD: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let good = GOOD.get_or_init(|| { let (j, b) = figure_gltf(None); glb(&j, &b) });
        let mut bytes = good.clone();
        let i = at % bytes.len();
        bytes[i] = val;
        bytes.truncate(bytes.len() - cut % 64);
        let _ = Model::from_bytes(&bytes, None);
    }
}

#[test]
fn base64_decodes_with_and_without_padding() {
    use termarc_mesh::model::base64;
    assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
    assert_eq!(base64("aGVsbG8").unwrap(), b"hello");
    assert_eq!(base64("").unwrap(), b"");
    assert!(base64("a$b").is_none());
}
