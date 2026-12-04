//! The manifest parses, and every Poly Haven entry is pinned in the lock (no network).
#![allow(missing_docs)]

use hollowreach::assets::{Kind, manifest};

#[test]
fn the_manifest_is_complete_and_locked() {
    let m = manifest().unwrap();
    assert!(m.iter().filter(|e| e.kind == Kind::Texture).count() >= 10);
    assert!(m.iter().filter(|e| e.kind == Kind::Model).count() >= 20);
    assert!(m.iter().filter(|e| e.kind == Kind::Hdri).count() >= 4);
    assert!(
        m.iter().all(|e| !e.usage.is_empty()),
        "every asset says what it's for"
    );
    let lock = include_str!("../assets.lock");
    for e in m.iter().filter(|e| e.kind != Kind::Manual) {
        assert!(
            lock.contains(&format!("\"id\": \"{}\"", e.id)),
            "{} is not in assets.lock",
            e.id
        );
    }
    // every locked file has an md5
    assert_eq!(
        lock.matches("\"md5\": \"").count(),
        lock.matches("\"path\":").count()
    );
}
