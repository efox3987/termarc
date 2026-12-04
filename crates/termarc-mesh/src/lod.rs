//! Levels of detail: cheaper meshes for distant objects.
//!
//! [`simplify`] merges vertices that fall in the same grid cell and face the same way
//! (vertex clustering), then drops the triangles that collapse. It's fast and keeps skin
//! weights, but doesn't preserve fine silhouettes; it's meant for distant crowds. A
//! [`LodChain`] picks a level by distance.

use std::collections::HashMap;
use std::sync::Arc;

use crate::{Mesh, Vec3, Vec4, Vertex};

/// A coarser copy of `mesh`: vertices merged per `cell`-sized cube and per facing (six
/// directions), positions and normals averaged; triangles that collapse are dropped.
pub fn simplify(mesh: &Mesh, cell: f32) -> Arc<Mesh> {
    let cell = cell.max(1e-6);
    let facing = |n: Vec3| {
        let a = [n.x, n.y, n.z];
        let k = (0..3)
            .max_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs()))
            .unwrap_or(2);
        (k as u8) * 2 + u8::from(a[k] < 0.0)
    };
    let mut cluster: HashMap<(i32, i32, i32, u8), u32> = HashMap::new();
    let mut map = Vec::with_capacity(mesh.vertices.len());
    // per cluster: summed position and normal, count, first vertex
    let mut acc: Vec<(Vec3, Vec3, f32, usize)> = Vec::new();
    for (i, v) in mesh.vertices.iter().enumerate() {
        let key = (
            (v.pos.x / cell).floor() as i32,
            (v.pos.y / cell).floor() as i32,
            (v.pos.z / cell).floor() as i32,
            facing(v.normal),
        );
        let id = *cluster.entry(key).or_insert_with(|| {
            acc.push((Vec3::ZERO, Vec3::ZERO, 0.0, i));
            (acc.len() - 1) as u32
        });
        let a = &mut acc[id as usize];
        a.0 += v.pos;
        a.1 += v.normal;
        a.2 += 1.0;
        map.push(id);
    }
    let vertices: Vec<Vertex> = acc
        .iter()
        .map(|(p, n, c, first)| Vertex {
            pos: *p / *c,
            normal: if n.length_sq() > 0.0 {
                n.normalize()
            } else {
                mesh.vertices[*first].normal
            },
            uv: mesh.vertices[*first].uv,
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut indices = Vec::new();
    for t in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (map[t[0] as usize], map[t[1] as usize], map[t[2] as usize]);
        if a == b || b == c || a == c {
            continue;
        }
        // the same triangle twice (any rotation) draws once
        let r = if a < b && a < c {
            (a, b, c)
        } else if b < c {
            (b, c, a)
        } else {
            (c, a, b)
        };
        if seen.insert(r) {
            indices.extend_from_slice(&[a, b, c]);
        }
    }
    if mesh.is_skinned() {
        let joints = acc.iter().map(|a| mesh.joints[a.3]).collect();
        let weights = acc.iter().map(|a| mesh.weights[a.3]).collect();
        let tangents: Vec<Vec4> = acc.iter().map(|a| mesh.tangents[a.3]).collect();
        Mesh::skinned(vertices, indices, joints, weights, Some(tangents))
    } else {
        let tangents = acc.iter().map(|a| mesh.tangents[a.3]).collect();
        Mesh::with_tangents(vertices, indices, tangents)
    }
}

/// Meshes by distance: each level is used up to its distance, the last beyond.
#[derive(Clone, Debug)]
pub struct LodChain {
    /// (mesh, used up to this distance), nearest first.
    pub levels: Vec<(Arc<Mesh>, f32)>,
}

impl LodChain {
    /// `mesh` at full detail up to `near`, then a level per entry of `steps` (cell size,
    /// up to distance), the last one forever.
    pub fn build(mesh: &Arc<Mesh>, near: f32, steps: &[(f32, f32)]) -> LodChain {
        let mut levels = vec![(mesh.clone(), near)];
        for &(cell, to) in steps {
            levels.push((simplify(mesh, cell), to));
        }
        LodChain { levels }
    }

    /// The mesh for something `distance` away.
    pub fn pick(&self, distance: f32) -> &Arc<Mesh> {
        self.levels
            .iter()
            .find(|(_, d)| distance <= *d)
            .or(self.levels.last())
            .map(|(m, _)| m)
            .expect("a level")
    }
}
