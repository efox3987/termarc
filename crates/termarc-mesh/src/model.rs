//! glTF 2.0 models (`.glb`, or `.gltf` with `.bin` files and images beside it, or data
//! URIs).
//!
//! A [`Model`] is a list of [`Part`]s, its skeletons and its clips:
//! - **Parts:** one mesh, material and transform per primitive.
//! - **Skeletons:** one per glTF skin, joints reordered parents-first.
//! - **Clips:** each glTF animation, retargeted to the joints of the first skin.
//!
//! **Axes:** glTF is y-up and termarc is z-up, so the loader rotates every part a quarter
//! turn about x. A glTF character facing +z then faces −y; turn it with the instance
//! transform.
//!
//! **Skinned parts:** their transform is the skeleton's parent space (the joint root's
//! ancestors, axis-corrected). Skin matrices are computed relative to it, which is
//! equivalent to glTF's world-space rule.
//!
//! **Supported:** triangle primitives (strips and fans are converted), indexed or not;
//! positions, normals (derived when missing), tangents, the first UV set; up to four
//! joints per vertex; base colour, metal/roughness, occlusion (packed into the ARM map),
//! normal and emissive factors with their textures (PNG or JPEG); step, linear and cubic
//! keys.
//!
//! **Not supported:** morph targets, multiple UV sets, texture transforms, per-sampler
//! wrap modes (everything repeats), alpha blending (blended materials are cut out at 0.5),
//! cameras and lights in the file, and animations of nodes that aren't joints.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::path::Path;
use std::sync::Arc;

use gltf::Gltf;
use gltf::animation::util::ReadOutputs;

use crate::anim::{Channel, Clip, Interp, Joint, Skeleton, Transform, Values};
use crate::{
    Color, ColorSpace, Instance, Mat4, Material, Mesh, MeshTexture, Quat, Scene3D, Skinning, Vec3,
    Vec4, Vertex,
};

/// One drawable piece of a model.
#[derive(Clone, Debug)]
pub struct Part {
    /// Its node's name (or the mesh's).
    pub name: String,
    /// The mesh.
    pub mesh: Arc<Mesh>,
    /// Its material.
    pub material: Material,
    /// Model space: the node's transform, or a skinned part's skeleton parent space.
    pub transform: Mat4,
    /// The skeleton that deforms it.
    pub skin: Option<usize>,
}

/// A loaded model.
#[derive(Clone, Debug, Default)]
pub struct Model {
    /// Parts.
    pub parts: Vec<Part>,
    /// Skeletons, one per glTF skin.
    pub skeletons: Vec<Arc<Skeleton>>,
    /// Animations of the first skeleton.
    pub clips: Vec<Arc<Clip>>,
    /// Model-space bounds of the parts at rest (min, max).
    pub bounds: (Vec3, Vec3),
}

impl Model {
    /// The clip called `name`.
    pub fn clip(&self, name: &str) -> Option<&Arc<Clip>> {
        self.clips.iter().find(|c| c.name == name)
    }

    /// The model's instances at `at`. Skinned parts take `pose` (the first skeleton's skin
    /// matrices or bake).
    pub fn instances(&self, at: Mat4, pose: &Skinning) -> impl Iterator<Item = Instance> + '_ {
        let pose = pose.clone();
        self.parts.iter().map(move |p| {
            let i = Instance::new(p.mesh.clone(), p.material.clone(), at * p.transform);
            if p.skin == Some(0) {
                i.posed(pose.clone())
            } else {
                i
            }
        })
    }

    /// Add the model's instances to `scene`.
    pub fn add_to(&self, scene: &mut Scene3D, at: Mat4, pose: &Skinning) {
        scene.instances.extend(self.instances(at, pose));
    }

    /// Load a `.glb` or `.gltf` file (buffers and images it names are read beside it).
    pub fn load(path: impl AsRef<Path>) -> Result<Model, String> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        Model::from_bytes(&bytes, Some(dir)).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Load from bytes. External files resolve against `dir` (none: only embedded data).
    pub fn from_bytes(bytes: &[u8], dir: Option<&Path>) -> Result<Model, String> {
        let g = Gltf::from_slice(bytes).map_err(|e| format!("glTF: {e}"))?;
        let buffers = load_buffers(&g, dir)?;
        Loader {
            g: &g,
            buffers: &buffers,
            dir,
            images: HashMap::new(),
        }
        .run()
    }
}

/// glTF y-up → termarc z-up.
pub fn axis() -> Mat4 {
    Mat4::rotation(Quat::from_axis_angle(Vec3::X, FRAC_PI_2))
}

fn load_buffers(g: &Gltf, dir: Option<&Path>) -> Result<Vec<Vec<u8>>, String> {
    let mut out = Vec::new();
    for b in g.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => g
                .blob
                .clone()
                .ok_or("the GLB has no binary chunk for buffer 0")?,
            gltf::buffer::Source::Uri(uri) => read_uri(uri, dir)?,
        };
        if data.len() < b.length() {
            return Err(format!(
                "buffer {} is {} bytes, shorter than its declared {}",
                b.index(),
                data.len(),
                b.length()
            ));
        }
        out.push(data);
    }
    Ok(out)
}

fn read_uri(uri: &str, dir: Option<&Path>) -> Result<Vec<u8>, String> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest
            .split_once(";base64,")
            .ok_or("a data URI that isn't base64")?;
        return base64(data).ok_or_else(|| "bad base64 in a data URI".to_string());
    }
    let dir = dir.ok_or_else(|| format!("{uri}: no directory to read external files from"))?;
    let name = percent_decode(uri);
    if name.contains("..") || Path::new(&name).is_absolute() {
        return Err(format!("{uri}: only files beside the model are read"));
    }
    std::fs::read(dir.join(&name)).map_err(|e| format!("{name}: {e}"))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Standard base64 (padding optional, whitespace ignored).
pub fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

struct Loader<'a> {
    g: &'a Gltf,
    buffers: &'a [Vec<u8>],
    dir: Option<&'a Path>,
    /// Decoded images by (index, colour space).
    images: HashMap<(usize, bool), Arc<MeshTexture>>,
}

fn local(n: &gltf::Node) -> Transform {
    let (t, r, s) = n.transform().decomposed();
    Transform {
        t: Vec3::new(t[0], t[1], t[2]),
        r: Quat::new(r[0], r[1], r[2], r[3]).normalize(),
        s: Vec3::new(s[0], s[1], s[2]),
    }
}

fn mat(m: [[f32; 4]; 4]) -> Mat4 {
    Mat4::from_cols_array(std::array::from_fn(|i| m[i / 4][i % 4]))
}

impl Loader<'_> {
    fn run(mut self) -> Result<Model, String> {
        let g = self.g;
        let nodes: Vec<gltf::Node> = g.nodes().collect();
        let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
        for n in &nodes {
            for c in n.children() {
                parent[c.index()] = Some(n.index());
            }
        }
        // node globals (axis-corrected), roots of the default scene first
        let mut global: Vec<Option<Mat4>> = vec![None; nodes.len()];
        let roots: Vec<gltf::Node> = match g.default_scene().or_else(|| g.scenes().next()) {
            Some(s) => s.nodes().collect(),
            None => nodes
                .iter()
                .filter(|n| parent[n.index()].is_none())
                .cloned()
                .collect(),
        };
        let mut stack: Vec<(gltf::Node, Mat4)> = roots.into_iter().map(|n| (n, axis())).collect();
        let mut guard = 0;
        while let Some((n, up)) = stack.pop() {
            guard += 1;
            if guard > 1_000_000 || global[n.index()].is_some() {
                continue;
            }
            let m = up * local(&n).matrix();
            global[n.index()] = Some(m);
            for c in n.children() {
                stack.push((c, m));
            }
        }
        // skins → skeletons (joints parents-first), and each skin's joint remap
        let mut skeletons = Vec::new();
        let mut remaps: Vec<Vec<u16>> = Vec::new();
        let mut skin_space: Vec<Mat4> = Vec::new();
        let mut joint_of: Vec<HashMap<usize, usize>> = Vec::new();
        for skin in g.skins() {
            let js: Vec<usize> = skin.joints().map(|j| j.index()).collect();
            if js.is_empty() || js.len() > u16::MAX as usize {
                return Err(format!("skin {} has {} joints", skin.index(), js.len()));
            }
            let ibm: Vec<Mat4> = skin
                .reader(|b| self.buffers.get(b.index()).map(|d| &d[..]))
                .read_inverse_bind_matrices()
                .map(|it| it.map(mat).collect())
                .unwrap_or_else(|| vec![Mat4::IDENTITY; js.len()]);
            let set: HashMap<usize, usize> = js.iter().enumerate().map(|(i, &n)| (n, i)).collect();
            // parents-first order
            let depth = |mut n: usize| {
                let mut d = 0;
                while let Some(p) = parent[n].filter(|p| set.contains_key(p)) {
                    d += 1;
                    n = p;
                    if d > js.len() {
                        break;
                    }
                }
                d
            };
            let mut order: Vec<usize> = (0..js.len()).collect();
            order.sort_by_key(|&i| (depth(js[i]), i));
            let mut new_index = vec![0u16; js.len()];
            for (k, &i) in order.iter().enumerate() {
                new_index[i] = k as u16;
            }
            // the skeleton's parent space: the first root joint's parent's global
            let root = js[order[0]];
            let space = parent[root].and_then(|p| global[p]).unwrap_or_else(axis);
            let joints: Vec<Joint> = order
                .iter()
                .map(|&i| {
                    let n = &nodes[js[i]];
                    Joint {
                        name: n.name().unwrap_or("").to_string(),
                        parent: parent[js[i]]
                            .and_then(|p| set.get(&p))
                            .map(|&pi| new_index[pi] as usize),
                        rest: local(n),
                        inverse_bind: ibm.get(i).copied().unwrap_or(Mat4::IDENTITY),
                    }
                })
                .collect();
            // root joints whose parent isn't the first root's parent: fold the difference in
            let sp_inv = space.inverse();
            let mut joints = joints;
            for (k, &i) in order.iter().enumerate() {
                if joints[k].parent.is_none() && parent[js[i]] != parent[root] {
                    let up = parent[js[i]].and_then(|p| global[p]).unwrap_or_else(axis);
                    let m = sp_inv * up * joints[k].rest.matrix();
                    joints[k].rest = decompose(&m);
                }
            } // glTF's inverse bind matrices stay as they are: with joint globals relative to
            // the skeleton's parent space P and the part placed at axis · P, a vertex at
            // bind lands at axis · P · P⁻¹ · v = axis · v, as glTF's world rule says

            skeletons.push(Skeleton::new(joints));
            remaps.push(new_index);
            skin_space.push(space);
            joint_of.push(js.iter().enumerate().map(|(i, &n)| (n, i)).collect());
        }
        // parts
        let mut parts = Vec::new();
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for n in &nodes {
            let Some(mesh) = n.mesh() else { continue };
            let Some(gm) = global[n.index()] else {
                continue;
            };
            let skin = n.skin().map(|s| s.index());
            for (pi, prim) in mesh.primitives().enumerate() {
                let remap = skin.and_then(|s| remaps.get(s));
                let Some(m) = self.primitive(&prim, remap)? else {
                    continue;
                };
                let transform = match skin {
                    Some(s) => skin_space[s],
                    None => gm,
                };
                let material = self.material(&prim.material())?;
                for v in [m.bounds.0, m.bounds.1] {
                    let p = transform.transform_point(v);
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                parts.push(Part {
                    name: n
                        .name()
                        .or(mesh.name())
                        .map_or_else(|| format!("mesh{}.{pi}", mesh.index()), str::to_string),
                    mesh: m,
                    material,
                    transform,
                    skin,
                });
            }
        }
        if parts.is_empty() {
            lo = Vec3::ZERO;
            hi = Vec3::ZERO;
        }
        // clips for the first skin
        let mut clips = Vec::new();
        if let (Some(map), Some(remap)) = (joint_of.first(), remaps.first()) {
            for a in g.animations() {
                let mut channels = Vec::new();
                for ch in a.channels() {
                    let target = ch.target().node().index();
                    let Some(&ji) = map.get(&target) else {
                        continue;
                    };
                    let joint = remap[ji] as usize;
                    let reader = ch.reader(|b| self.buffers.get(b.index()).map(|d| &d[..]));
                    let Some(times) = reader.read_inputs() else {
                        continue;
                    };
                    let times: Vec<f32> = times.collect();
                    let interp = match ch.sampler().interpolation() {
                        gltf::animation::Interpolation::Step => Interp::Step,
                        gltf::animation::Interpolation::Linear => Interp::Linear,
                        gltf::animation::Interpolation::CubicSpline => Interp::Cubic,
                    };
                    let values = match reader.read_outputs() {
                        Some(ReadOutputs::Translations(t)) => {
                            Values::Translation(t.map(|v| Vec3::new(v[0], v[1], v[2])).collect())
                        }
                        Some(ReadOutputs::Scales(t)) => {
                            Values::Scale(t.map(|v| Vec3::new(v[0], v[1], v[2])).collect())
                        }
                        Some(ReadOutputs::Rotations(r)) => Values::Rotation(
                            r.into_f32()
                                .map(|q| Quat::new(q[0], q[1], q[2], q[3]))
                                .collect(),
                        ),
                        _ => continue,
                    };
                    let per = if interp == Interp::Cubic { 3 } else { 1 };
                    let len = match &values {
                        Values::Translation(v) | Values::Scale(v) => v.len(),
                        Values::Rotation(v) => v.len(),
                    };
                    if times.is_empty() || len < times.len() * per {
                        return Err(format!(
                            "animation {}: {} keys but {len} values",
                            a.index(),
                            times.len()
                        ));
                    }
                    if times.windows(2).any(|w| {
                        !matches!(
                            w[1].partial_cmp(&w[0]),
                            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
                        )
                    }) {
                        return Err(format!("animation {}: key times out of order", a.index()));
                    }
                    channels.push(Channel {
                        joint,
                        interp,
                        times,
                        values,
                    });
                }
                let name = a
                    .name()
                    .map_or_else(|| format!("animation{}", a.index()), str::to_string);
                clips.push(Clip::new(name, channels, Vec::new()));
            }
        }
        Ok(Model {
            parts,
            skeletons,
            clips,
            bounds: (lo, hi),
        })
    }

    fn primitive(
        &mut self,
        p: &gltf::Primitive,
        remap: Option<&Vec<u16>>,
    ) -> Result<Option<Arc<Mesh>>, String> {
        use gltf::mesh::Mode;
        let r = p.reader(|b| self.buffers.get(b.index()).map(|d| &d[..]));
        let Some(pos) = r.read_positions() else {
            return Ok(None);
        };
        let pos: Vec<Vec3> = pos.map(|v| Vec3::new(v[0], v[1], v[2])).collect();
        let n = pos.len();
        let raw: Vec<u32> = match r.read_indices() {
            Some(i) => i.into_u32().collect(),
            None => (0..n as u32).collect(),
        };
        if let Some(bad) = raw.iter().find(|&&i| i as usize >= n) {
            return Err(format!("index {bad} past {n} vertices"));
        }
        let indices: Vec<u32> = match p.mode() {
            Mode::Triangles => raw,
            Mode::TriangleStrip => (0..raw.len().saturating_sub(2))
                .flat_map(|i| {
                    if i % 2 == 0 {
                        [raw[i], raw[i + 1], raw[i + 2]]
                    } else {
                        [raw[i + 1], raw[i], raw[i + 2]]
                    }
                })
                .collect(),
            Mode::TriangleFan => (1..raw.len().saturating_sub(1))
                .flat_map(|i| [raw[0], raw[i], raw[i + 1]])
                .collect(),
            _ => return Ok(None),
        };
        let normals: Vec<Vec3> = match r.read_normals() {
            Some(it) => it.map(|v| Vec3::new(v[0], v[1], v[2])).collect(),
            None => smooth_normals(&pos, &indices),
        };
        let uvs: Vec<[f32; 2]> = match r.read_tex_coords(0) {
            Some(t) => t.into_f32().collect(),
            None => vec![[0.0; 2]; n],
        };
        let tangents: Option<Vec<Vec4>> = r
            .read_tangents()
            .map(|t| t.map(|v| Vec4::new(v[0], v[1], v[2], v[3])).collect());
        let vertices: Vec<Vertex> = (0..n)
            .map(|i| Vertex {
                pos: pos[i],
                normal: normals.get(i).copied().unwrap_or(Vec3::Z).normalize(),
                uv: uvs.get(i).copied().unwrap_or([0.0; 2]),
            })
            .collect();
        let tangents = tangents.filter(|t| t.len() == n);
        if let (Some(remap), Some(j), Some(w)) = (remap, r.read_joints(0), r.read_weights(0)) {
            let joints: Vec<[u16; 4]> = j
                .into_u16()
                .map(|j| j.map(|x| remap.get(x as usize).copied().unwrap_or(0)))
                .collect();
            let weights: Vec<[f32; 4]> = w.into_f32().collect();
            return Ok(Some(Mesh::skinned(
                vertices, indices, joints, weights, tangents,
            )));
        }
        Ok(Some(match tangents {
            Some(t) => Mesh::with_tangents(vertices, indices, t),
            None => Mesh::new(vertices, indices),
        }))
    }

    fn image(&mut self, index: usize, srgb: bool) -> Result<Arc<MeshTexture>, String> {
        if let Some(t) = self.images.get(&(index, srgb)) {
            return Ok(t.clone());
        }
        let img = self
            .g
            .images()
            .nth(index)
            .ok_or_else(|| format!("no image {index}"))?;
        let bytes = match img.source() {
            gltf::image::Source::View { view, .. } => {
                let b = self
                    .buffers
                    .get(view.buffer().index())
                    .ok_or("an image's buffer is missing")?;
                let (o, l) = (view.offset(), view.length());
                b.get(o..o + l)
                    .ok_or("an image's view is out of range")?
                    .to_vec()
            }
            gltf::image::Source::Uri { uri, .. } => read_uri(uri, self.dir)?,
        };
        let t = decode_image(
            &bytes,
            if srgb {
                ColorSpace::Srgb
            } else {
                ColorSpace::Linear
            },
        )?;
        self.images.insert((index, srgb), t.clone());
        Ok(t)
    }

    fn material(&mut self, m: &gltf::Material) -> Result<Material, String> {
        let pbr = m.pbr_metallic_roughness();
        let f = pbr.base_color_factor();
        let to8 = |l: f32| {
            let l = l.clamp(0.0, 1.0);
            let s = if l <= 0.003_130_8 {
                l * 12.92
            } else {
                1.055 * l.powf(1.0 / 2.4) - 0.055
            };
            (s * 255.0).round() as u8
        };
        let mut out = Material {
            color: Color::rgb(to8(f[0]), to8(f[1]), to8(f[2])),
            roughness: pbr.roughness_factor(),
            metallic: pbr.metallic_factor(),
            ..Material::default()
        };
        if let Some(t) = pbr.base_color_texture() {
            out.texture = Some(self.image(t.texture().source().index(), true)?);
        }
        if let Some(t) = m.normal_texture() {
            out.normal_map = Some(self.image(t.texture().source().index(), false)?);
        }
        let mr = pbr
            .metallic_roughness_texture()
            .map(|t| t.texture().source().index());
        let occ = m.occlusion_texture().map(|t| t.texture().source().index());
        out.arm = match (occ, mr) {
            (None, None) => None,
            // packed ORM, or roughness/metal alone (no occlusion: treat R as 1 unless
            // it's the same image)
            (o, Some(mr)) => {
                let t = self.image(mr, false)?;
                if o == Some(mr) {
                    Some(t)
                } else {
                    let occ = o.map(|o| self.image(o, false)).transpose()?;
                    Some(pack_arm(&t, occ.as_deref()))
                }
            }
            (Some(o), None) => {
                let t = self.image(o, false)?;
                // occlusion only: roughness and metal from the factors
                Some(MeshTexture::from_fn_linear(t.width, t.height, |x, y| {
                    let i = ((y * t.width + x) * 4) as usize;
                    [t.rgba[i], 255, 255, 255]
                }))
            }
        };
        let e = m.emissive_factor();
        let strength = m.emissive_strength().unwrap_or(1.0);
        if e.iter().any(|&v| v > 0.0) {
            let k = e[0].max(e[1]).max(e[2]);
            out.emissive = Color::rgb(to8(e[0] / k), to8(e[1] / k), to8(e[2] / k));
            out.emissive_strength = k * strength;
        }
        Ok(out)
    }
}

/// An ARM map from a metal/roughness map (G, B) and an optional occlusion map (R), the
/// occlusion sampled nearest when sizes differ.
fn pack_arm(mr: &MeshTexture, occ: Option<&MeshTexture>) -> Arc<MeshTexture> {
    MeshTexture::from_fn_linear(mr.width, mr.height, |x, y| {
        let i = ((y * mr.width + x) * 4) as usize;
        let ao = occ.map_or(255, |o| {
            let ox = x * o.width / mr.width;
            let oy = y * o.height / mr.height;
            o.rgba[((oy * o.width + ox) * 4) as usize]
        });
        [ao, mr.rgba[i + 1], mr.rgba[i + 2], 255]
    })
}

/// A PNG or JPEG as a texture.
pub fn decode_image(bytes: &[u8], space: ColorSpace) -> Result<Arc<MeshTexture>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("image: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(format!("image of {w}×{h}"));
    }
    Ok(MeshTexture::with_space(w, h, rgba.into_raw(), space))
}

/// Area-weighted vertex normals.
fn smooth_normals(pos: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; pos.len()];
    for t in indices.chunks_exact(3) {
        let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        let f = (b - a).cross(c - a);
        for &i in t {
            n[i as usize] += f;
        }
    }
    n.into_iter()
        .map(|v| {
            if v.length_sq() > 0.0 {
                v.normalize()
            } else {
                Vec3::Z
            }
        })
        .collect()
}

/// A rigid transform (with scale) back from a matrix.
fn decompose(m: &Mat4) -> Transform {
    let c = [m.cols[0].xyz(), m.cols[1].xyz(), m.cols[2].xyz()];
    let s = Vec3::new(c[0].length(), c[1].length(), c[2].length());
    let r = [
        c[0] / s.x.max(1e-12),
        c[1] / s.y.max(1e-12),
        c[2] / s.z.max(1e-12),
    ];
    // rotation matrix → quaternion
    let (m00, m11, m22) = (r[0].x, r[1].y, r[2].z);
    let tr = m00 + m11 + m22;
    let q = if tr > 0.0 {
        let k = 0.5 / (tr + 1.0).sqrt();
        Quat::new(
            (r[1].z - r[2].y) * k,
            (r[2].x - r[0].z) * k,
            (r[0].y - r[1].x) * k,
            0.25 / k,
        )
    } else if m00 > m11 && m00 > m22 {
        let k = 2.0 * (1.0 + m00 - m11 - m22).sqrt();
        Quat::new(
            0.25 * k,
            (r[1].x + r[0].y) / k,
            (r[2].x + r[0].z) / k,
            (r[1].z - r[2].y) / k,
        )
    } else if m11 > m22 {
        let k = 2.0 * (1.0 + m11 - m00 - m22).sqrt();
        Quat::new(
            (r[1].x + r[0].y) / k,
            0.25 * k,
            (r[2].y + r[1].z) / k,
            (r[2].x - r[0].z) / k,
        )
    } else {
        let k = 2.0 * (1.0 + m22 - m00 - m11).sqrt();
        Quat::new(
            (r[2].x + r[0].z) / k,
            (r[2].y + r[1].z) / k,
            0.25 * k,
            (r[0].y - r[1].x) / k,
        )
    };
    Transform {
        t: m.cols[3].xyz(),
        r: q.normalize(),
        s,
    }
}
