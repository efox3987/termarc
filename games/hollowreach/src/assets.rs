//! Where Hollowreach's CC0 assets live, and whether they're present.
//!
//! The binaries aren't committed: `scripts/fetch_assets.py` downloads them (pinned by
//! `assets.lock`). Every asset has a procedural stand-in, so the game, its tests and CI run
//! without them.

use std::path::{Path, PathBuf};

/// The kinds of asset in the manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A PBR texture set (albedo, normal, AO/roughness/metal).
    Texture,
    /// An environment map.
    Hdri,
    /// A glTF model with its textures.
    Model,
    /// A pack the player downloads by hand.
    Manual,
}

/// One manifest entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Kind.
    pub kind: Kind,
    /// Source id (Poly Haven id, or a folder under `assets/`).
    pub id: String,
    /// What the game uses it for.
    pub usage: String,
}

/// The manifest, compiled in.
pub const MANIFEST: &str = include_str!("../assets.manifest");

/// Parse the manifest (`kind id usage...`, `#` comments).
pub fn manifest() -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for (n, line) in MANIFEST.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (kind, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim_start();
        let (id, usage) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let kind = match kind {
            "texture" => Kind::Texture,
            "hdri" => Kind::Hdri,
            "model" => Kind::Model,
            "manual" => Kind::Manual,
            other => return Err(format!("assets.manifest:{}: unknown kind {other:?}", n + 1)),
        };
        if id.is_empty() {
            return Err(format!("assets.manifest:{}: missing id", n + 1));
        }
        out.push(Entry {
            kind,
            id: id.to_string(),
            usage: usage.trim().to_string(),
        });
    }
    Ok(out)
}

/// The asset folder (`games/hollowreach/assets`, or `$HOLLOWREACH_ASSETS`).
pub fn root() -> PathBuf {
    std::env::var_os("HOLLOWREACH_ASSETS").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
        PathBuf::from,
    )
}

/// The main file of an entry, relative to [`root`], as `fetch_assets.py` lays it out.
pub fn main_file(e: &Entry) -> PathBuf {
    match e.kind {
        Kind::Texture => PathBuf::from(format!("textures/{0}/{0}_diffuse_1k.jpg", e.id)),
        Kind::Hdri => PathBuf::from(format!("hdris/{}_1k.hdr", e.id)),
        Kind::Model => PathBuf::from(format!("models/{0}/{0}.gltf", e.id)),
        Kind::Manual => PathBuf::from(&e.id),
    }
}

/// Whether an entry is on disk.
pub fn present(e: &Entry) -> bool {
    root().join(main_file(e)).exists()
}
