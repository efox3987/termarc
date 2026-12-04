//! Render every sound-effect preset (three seeds each) to WAV files for listening:
//! `cargo run -p termarc-audio --example presets -- [dir]` (default: the system temp dir).

use termarc_audio::Preset;
use termarc_audio::wav::{self, Encoding};

fn main() -> std::io::Result<()> {
    let dir = std::env::args()
        .nth(1)
        .map_or_else(|| std::env::temp_dir().join("termarc-presets"), Into::into);
    std::fs::create_dir_all(&dir)?;
    for p in Preset::ALL {
        for seed in 0..3 {
            let path = dir.join(format!("{}-{seed}.wav", p.name()));
            wav::write_sound(&path, &p.sound(48_000, seed), Encoding::Pcm16)?;
        }
        println!("{:<10} {}", p.name(), p.sfx());
    }
    println!("written to {}", dir.display());
    Ok(())
}
