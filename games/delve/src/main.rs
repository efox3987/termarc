//! Delve on the terminal. Usage: `delve [--gpu] [--lighting] [--seed N] [--mute] [--volume 0-100] [--record FILE | --replay FILE [--speed X]]`.
//! Sound plays on the default device (silently without one, or with `--mute` or
//! `TERMARC_AUDIO=off`).

use termarc::prelude::*;

fn main() -> termarc::Result<()> {
    let mut mute = false;
    let mut volume = 80u32;
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_secs());
    let mut seed_given = false;
    let mut debug_panic = false;
    let mut record: Option<String> = None;
    let mut replay: Option<String> = None;
    let mut speed = 1.0f32;
    let mut gpu = false;
    let mut lighting = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => {
                seed = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| termarc::Error::config("--seed needs a number"))?;
                seed_given = true;
            }
            "--record" => {
                record = Some(
                    args.next()
                        .ok_or_else(|| termarc::Error::config("--record needs a file"))?,
                );
            }
            "--replay" => {
                replay = Some(
                    args.next()
                        .ok_or_else(|| termarc::Error::config("--replay needs a file"))?,
                );
            }
            "--mute" => mute = true,
            "--volume" => {
                volume = args
                    .next()
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or_else(|| termarc::Error::config("--volume needs a number 0-100"))?
                    .min(100);
            }
            "--speed" => {
                speed = args.next().and_then(|s| s.parse().ok()).ok_or_else(|| {
                    termarc::Error::config("--speed needs a number (0 = as fast as possible)")
                })?;
            }
            "--debug-panic" => debug_panic = true,
            "--gpu" => gpu = true,
            "--lighting" => lighting = true,
            "-h" | "--help" => {
                println!(
                    "delve [--gpu] [--lighting] [--seed N] [--mute] [--volume 0-100] [--record FILE | --replay FILE [--speed X]]   a termarc roguelike"
                );
                return Ok(());
            }
            other => return Err(termarc::Error::config(format!("unknown argument {other}"))),
        }
    }
    let mut base = if gpu {
        App::new().with_backend(GpuBackend::with_options(GpuOptions {
            title: "Delve".into(),
            ..GpuOptions::default()
        })?)
    } else {
        App::new().with_backend(TerminalBackend::new()?)
    };
    if let Some(path) = &replay {
        let rec = Recording::load(path)?;
        if !seed_given {
            seed = rec
                .meta("seed")
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| termarc::Error::config("the replay has no seed; pass --seed"))?;
        }
        base = base.replay(
            rec,
            ReplayOptions {
                speed,
                ..Default::default()
            },
        );
    } else if let Some(path) = &record {
        base = base.record_to(path);
    }
    let mut app = delve::configure(base.with_plugin(termarc::audio::plugin(mute)), seed);
    app.world_mut()
        .insert_resource(delve::audio::SoundSettings {
            volume: volume as f32 / 100.0,
        });
    if lighting {
        app.world_mut()
            .insert_resource(delve::lighting::Lighting(true));
    }
    app.set_recording_meta("game", "delve");
    app.set_recording_meta("seed", seed.to_string());
    if debug_panic {
        // Crash mid-game (raw mode + alternate screen active) to verify terminal restoration.
        app.add_system(Stage::Update, |w: &mut World| {
            if w.resource::<Time>().frame >= 2 {
                panic!("debug panic: the terminal should be restored");
            }
        });
    }
    app.run()
}
