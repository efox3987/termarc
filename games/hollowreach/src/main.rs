//! Hollowreach (under construction). For now it reports which assets are present.

fn main() {
    let entries = hollowreach::assets::manifest().expect("manifest");
    let here = entries
        .iter()
        .filter(|e| hollowreach::assets::present(e))
        .count();
    println!(
        "Hollowreach is under construction. Assets: {here}/{} present in {}",
        entries.len(),
        hollowreach::assets::root().display()
    );
    for e in entries.iter().filter(|e| !hollowreach::assets::present(e)) {
        println!("  missing: {:?} {} ({})", e.kind, e.id, e.usage);
    }
}
