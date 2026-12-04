//! Render a song to WAV at each intensity, for listening:
//! `cargo run -p termarc-audio --example song -- [file.song] [dir]` (default: the bundled
//! demo, written to the system temp dir).

use std::sync::Arc;

use termarc_audio::wav::{self, Encoding};
use termarc_audio::{Command, MusicCommand, Song, SongRef, at_frame, render_offline};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let text = match args.next() {
        Some(path) => std::fs::read_to_string(path)?,
        None => include_str!("demo.song").to_string(),
    };
    let dir = args
        .next()
        .map_or_else(|| std::env::temp_dir().join("termarc-song"), Into::into);
    std::fs::create_dir_all(&dir)?;
    let song = Song::parse(&text)?;
    let rate = 48_000;
    let bars = 8.0 * f64::from(song.steps_per_bar()) * song.step_seconds();
    for level in 0..=3u8 {
        let cmds = [
            (0, Command::Music(MusicCommand::Intensity(level))),
            (
                0,
                Command::Music(MusicCommand::Play {
                    song: SongRef(Arc::new(song.compile(rate))),
                    fade: 0.0,
                    at_bar: false,
                }),
            ),
        ];
        let out = render_offline(rate, 8, &cmds, at_frame(bars as f32, rate) as usize);
        let path = dir.join(format!("intensity-{level}.wav"));
        wav::write(&path, &out, 2, rate, Encoding::Pcm16)?;
        println!("{}", path.display());
    }
    Ok(())
}
