//! The mixer under load: 128 voices (a third positional and occluded), reverb, a bus delay,
//! ducking, the limiter and a song. Each iteration renders 10 ms of 48 kHz stereo; the
//! budget is 5% of one core, i.e. under 0.5 ms per iteration.
#![allow(missing_docs)]
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use termarc_audio::{
    Bus, Command, DuckSettings, Listener, Mixer, MusicCommand, Params, ReverbSettings, Song,
    SongRef, Sound, Spatial, VoiceId,
};
use termarc_core::Vec2;

const RATE: u32 = 48_000;

fn loaded(voices: usize, fx: bool) -> Mixer {
    let mut m = Mixer::new(RATE, voices);
    if fx {
        m.apply(Command::Limiter(Some(0.98)));
        m.apply(Command::Reverb(ReverbSettings::default()));
        m.apply(Command::BusReverb {
            bus: Bus::Sfx,
            send: 0.3,
        });
        m.apply(Command::BusDelay {
            bus: Bus::Sfx,
            time: 0.25,
            feedback: 0.4,
            mix: 0.3,
        });
        m.apply(Command::Ducking(DuckSettings {
            amount: 0.4,
            ..Default::default()
        }));
        let song = Song::parse(include_str!("../examples/demo.song")).unwrap();
        m.apply(Command::Music(MusicCommand::Intensity(3)));
        m.apply(Command::Music(MusicCommand::Play {
            song: SongRef(Arc::new(song.compile(RATE))),
            fade: 0.0,
            at_bar: false,
        }));
    }
    m.apply(Command::Listener(Listener::new(Vec2::new(0.0, 0.0), 0.0)));
    for i in 0..voices {
        let f = 110.0 * (1.0 + i as f32 * 0.07);
        let s = Sound::from_fn(RATE, 1.0, move |t| {
            0.05 * (std::f32::consts::TAU * f * t).sin()
        });
        let spatial =
            (i % 3 == 0).then(|| Spatial::at(Vec2::new((i % 17) as f32 - 8.0, 4.0)).occluded(0.4));
        m.apply(Command::Play {
            id: VoiceId(i as u64 + 1),
            sound: s,
            params: Params {
                looped: true,
                pitch: 1.0 + (i % 5) as f32 * 0.01,
                reverb: 0.2,
                spatial,
                ..Default::default()
            },
        });
    }
    let mut warm = vec![0.0; 4096];
    m.render(&mut warm);
    m
}

fn bench(c: &mut Criterion) {
    let mut out = vec![0.0f32; 480 * 2]; // 10 ms
    let mut full = loaded(128, true);
    c.bench_function("mix_128_voices_fx_music_10ms", |b| {
        b.iter(|| full.render(&mut out))
    });
    let mut dry = loaded(128, false);
    c.bench_function("mix_128_voices_dry_10ms", |b| {
        b.iter(|| dry.render(&mut out))
    });
    let mut few = loaded(16, true);
    c.bench_function("mix_16_voices_fx_music_10ms", |b| {
        b.iter(|| few.render(&mut out))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
