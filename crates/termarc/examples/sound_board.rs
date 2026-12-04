//! Play sounds from the keyboard: a check that audio reaches your speakers. Run:
//! `cargo run -p termarc --release --example sound_board` (q quits). `TERMARC_AUDIO=off`
//! runs it silently.
//!
//! - `a s d f g h j k`: a C major scale (sine with a short envelope)
//! - `z`: a square blip, `x`: a noise burst, space: a chord
//! - `l`: start/stop a looping hum, `+`/`-`: volume, `m`: mute
#![allow(missing_docs)]

use termarc::audio::{self, Bus, Params, Sound, Tween, VoiceId};
use termarc::prelude::*;

const RATE: u32 = 48_000;

fn note(freq: f32, shape: fn(f32) -> f32, seconds: f32) -> Sound {
    Sound::from_fn(RATE, seconds, |t| {
        let attack = (t / 0.005).min(1.0);
        let decay = (1.0 - t / seconds).max(0.0).powf(1.5);
        0.35 * attack * decay * shape(freq * t)
    })
}

fn sine(p: f32) -> f32 {
    (std::f32::consts::TAU * p).sin()
}

fn square(p: f32) -> f32 {
    if p.fract() < 0.5 { 0.6 } else { -0.6 }
}

struct Board {
    scale: Vec<(char, Sound)>,
    blip: Sound,
    noise: Sound,
    hum: Sound,
    humming: Option<VoiceId>,
    last: String,
}

fn main() -> termarc::Result<()> {
    let keys = "asdfghjk";
    let freqs = [261.63, 293.66, 329.63, 349.23, 392.0, 440.0, 493.88, 523.25];
    let mut rng = Rng::seed_from_u64(1);
    let board = Board {
        scale: keys
            .chars()
            .zip(freqs)
            .map(|(k, f)| (k, note(f, sine, 0.8).named("note")))
            .collect(),
        blip: note(880.0, square, 0.08).named("blip"),
        noise: Sound::from_fn(RATE, 0.4, move |t| {
            0.4 * (1.0 - t / 0.4) * (rng.next_f32() * 2.0 - 1.0)
        })
        .named("noise"),
        hum: Sound::from_fn(RATE, 1.0, |t| {
            0.15 * (sine(110.0 * t) + 0.5 * sine(220.0 * t))
        })
        .named("hum"),
        humming: None,
        last: String::new(),
    };
    App::new()
        .with_backend(TerminalBackend::new()?)
        .loop_mode(LoopMode::Reactive { max_wait: None })
        .with_plugin(DefaultPlugins)
        .with_plugin(audio::plugin(false))
        .with_resource(board)
        .with_system(Stage::Update, |w: &mut World| {
            let keys: Vec<KeyEvent> = w.resource::<Input>().keys().to_vec();
            let mut board = w.resource_mut::<Board>();
            let mut audio = w.resource_mut::<Audio>();
            for k in keys {
                let KeyCode::Char(c) = k.code else { continue };
                match c {
                    'q' => {
                        drop(audio);
                        drop(board);
                        w.send_event(AppExit);
                        return;
                    }
                    ' ' => {
                        for i in [0, 2, 4] {
                            audio.play(&board.scale[i].1);
                        }
                        board.last = "chord".into();
                    }
                    'z' => {
                        audio.play(&board.blip);
                        board.last = "blip".into();
                    }
                    'x' => {
                        audio.play(&board.noise);
                        board.last = "noise".into();
                    }
                    'l' => match board.humming.take() {
                        Some(id) => {
                            audio.stop(id, 0.3);
                            board.last = "hum off".into();
                        }
                        None => {
                            let looped = Params {
                                looped: true,
                                bus: Bus::Ambience,
                                volume: 0.0,
                                ..Default::default()
                            };
                            let id = audio.play_with(&board.hum, looped);
                            audio.set(id, Tween::volume(1.0, 0.3));
                            board.humming = Some(id);
                            board.last = "hum on".into();
                        }
                    },
                    '+' | '=' => {
                        let v = (audio.master() + 0.1).min(2.0);
                        audio.set_master(v);
                    }
                    '-' => {
                        let v = (audio.master() - 0.1).max(0.0);
                        audio.set_master(v);
                    }
                    'm' => {
                        let m = !audio.muted();
                        audio.set_muted(m);
                    }
                    c => {
                        if let Some((_, s)) = board.scale.iter().find(|(k, _)| *k == c) {
                            audio.play(s);
                            board.last = format!("note {c}");
                        }
                    }
                }
            }
        })
        .with_system(Stage::Render, |w: &mut World| {
            let audio = w.resource::<Audio>();
            let board = w.resource::<Board>();
            let lines = [
                "termarc sound board".to_string(),
                String::new(),
                format!("output: {}", audio.output_name()),
                format!(
                    "volume {:.1}{}   sent {}   dropped {}",
                    audio.master(),
                    if audio.muted() { " (muted)" } else { "" },
                    audio.stats().sent,
                    audio.stats().dropped
                ),
                String::new(),
                "a s d f g h j k  scale    z blip   x noise   space chord".into(),
                "l loop hum   + - volume   m mute   q quit".into(),
                String::new(),
                format!("last: {}", board.last),
            ];
            let mut frame = w.resource_mut::<Frame>();
            let mut layer = frame.layer(0);
            for (y, l) in lines.iter().enumerate() {
                layer.text(
                    Point::new(2, 1 + y as i32),
                    l,
                    Style::fg(Color::rgb(200, 220, 255)),
                );
            }
        })
        .run()
}
