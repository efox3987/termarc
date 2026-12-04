//! The CC0 model packs, once downloaded (see ASSETS.md): every glTF loads, and the
//! characters are rigged and animated. Skipped while the packs are absent.
#![allow(missing_docs)]

use std::path::{Path, PathBuf};

use termarc::render::mesh::model::Model;

fn gltf_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            gltf_files(&p, out);
        } else if matches!(p.extension().and_then(|e| e.to_str()), Some("glb" | "gltf")) {
            out.push(p);
        }
    }
}

#[test]
fn every_downloaded_model_loads() {
    let dir = hollowreach::assets::root().join("quaternius");
    let mut files = Vec::new();
    gltf_files(&dir, &mut files);
    if files.is_empty() {
        eprintln!("skipped: no models under {} (see ASSETS.md)", dir.display());
        return;
    }
    files.sort();
    let (mut skinned, mut clips) = (0, 0);
    for f in &files {
        let m = Model::load(f).unwrap_or_else(|e| panic!("{e}"));
        assert!(!m.parts.is_empty(), "{}: no meshes", f.display());
        skinned += usize::from(!m.skeletons.is_empty());
        clips += m.clips.len();
        // sampling every clip on its skeleton stays finite
        if let Some(skel) = m.skeletons.first() {
            for c in &m.clips {
                for k in 0..=4 {
                    let pose = c.sample(skel, c.duration * k as f32 / 4.0);
                    assert!(
                        pose.skin(skel)
                            .iter()
                            .all(|m| m.to_cols_array().iter().all(|v| v.is_finite()))
                    );
                }
            }
        }
    }
    eprintln!("{} models, {skinned} rigged, {clips} clips", files.len());
    assert!(skinned > 0, "the character packs are rigged");
}
