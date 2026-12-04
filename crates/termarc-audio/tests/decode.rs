//! Decoding files and streaming them.
#![allow(missing_docs)]

use std::path::PathBuf;
use std::time::Duration;

use proptest::prelude::*;
use termarc_audio::analysis::{channel, dominant, peak, rms, tone};
use termarc_audio::decode::{self, load, load_at};
use termarc_audio::realtime::channel as rt_channel;
use termarc_audio::wav::{self, Encoding};
use termarc_audio::{Command, Mixer, Params, Sound, Stream, VoiceId, render_offline};

const RATE: u32 = 48_000;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("termarc-audio-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn sine(freq: f32, amp: f32, seconds: f32, rate: u32) -> Sound {
    Sound::from_fn(rate, seconds, |t| {
        amp * (std::f32::consts::TAU * freq * t).sin()
    })
}

#[test]
fn wav_files_decode_to_the_same_samples() {
    let s = sine(440.0, 0.6, 0.2, RATE);
    let f32_path = temp("float.wav");
    wav::write_sound(&f32_path, &s, Encoding::Float32).unwrap();
    assert_eq!(load(&f32_path).unwrap(), s, "float WAV is exact");
    let pcm_path = temp("pcm.wav");
    wav::write_sound(&pcm_path, &s, Encoding::Pcm16).unwrap();
    let back = load(&pcm_path).unwrap();
    assert_eq!(
        (back.frames(), back.rate(), back.channels()),
        (s.frames(), RATE, 1)
    );
    assert!(
        back.samples()
            .iter()
            .zip(s.samples())
            .all(|(a, b)| (a - b).abs() < 1.0 / 16_000.0)
    );
    // from memory too
    let bytes = std::fs::read(&f32_path).unwrap();
    assert_eq!(decode::decode(bytes, Some("wav")).unwrap(), s);
}

#[test]
fn flac_decodes_stereo_at_its_rate() {
    let s = load(fixture("tone440.flac")).unwrap();
    assert_eq!((s.channels(), s.rate()), (2, 44_100));
    assert!((s.duration() - 0.5).abs() < 0.01, "{}", s.duration());
    let l = channel(s.samples(), 0);
    let r = channel(s.samples(), 1);
    assert!((tone(&l, 44_100, 440.0) - 0.5).abs() < 0.01);
    assert!((tone(&r, 44_100, 440.0) - 0.25).abs() < 0.01);
}

#[test]
fn aiff_decodes_mono() {
    let s = load(fixture("tone660-mono.aiff")).unwrap();
    assert_eq!((s.channels(), s.rate()), (1, 22_050));
    assert!((dominant(s.samples(), 22_050, 300.0, 1000.0, 1.0) - 660.0).abs() <= 1.0);
    assert!((peak(s.samples()) - 0.5).abs() < 0.01);
}

#[test]
fn loading_at_the_mixer_rate_resamples() {
    let s = load_at(fixture("tone440.flac"), RATE).unwrap();
    assert_eq!(s.rate(), RATE);
    assert!((s.duration() - 0.5).abs() < 0.01);
    let l = channel(s.samples(), 0);
    assert!((tone(&l[2000..20_000], RATE, 440.0) - 0.5).abs() < 0.01);
}

#[test]
fn bad_files_are_errors_that_name_the_file() {
    let e = load("/no/such/file.ogg").unwrap_err();
    assert!(e.to_string().contains("/no/such/file.ogg"), "{e}");
    let junk = temp("junk.mp3");
    std::fs::write(&junk, b"this is not audio at all, not even a little").unwrap();
    assert!(load(&junk).is_err());
    assert!(decode::decode(Vec::new(), None).is_err());
    assert!(
        Stream::file("/no/such/music.flac", RATE, None, 1.0).is_err(),
        "checked when opened"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn corrupt_files_never_panic(seed in any::<u64>(), flips in 1usize..40, cut in 0usize..16_000) {
        let mut rng = seed | 1;
        let mut next = || { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; rng };
        for (bytes, ext) in [
            (std::fs::read(fixture("tone440.flac")).unwrap(), "flac"),
            (wav::encode(sine(300.0, 0.5, 0.05, RATE).samples(), 1, RATE, Encoding::Pcm16), "wav"),
            (std::fs::read(fixture("tone660-mono.aiff")).unwrap(), "aiff"),
        ] {
            let mut b = bytes.clone();
            for _ in 0..flips {
                let i = (next() as usize) % b.len();
                b[i] ^= (next() & 0xff) as u8 | 1;
            }
            b.truncate(b.len().saturating_sub(cut % b.len()));
            // error or sound, but never a panic, and never NaN
            if let Ok(s) = decode::decode(b, Some(ext)) {
                prop_assert!(s.samples().iter().all(|v| v.is_finite()));
            }
        }
    }
}

/// Render a voice through the real-time channel, waiting for the stream to keep ahead.
fn render_stream(stream: &Stream, params: Params, frames: usize) -> Vec<f32> {
    let (mut tx, mut rx) = rt_channel(Mixer::new(RATE, 8), 16);
    tx.send(Command::PlayStream {
        id: VoiceId(1),
        stream: stream.clone(),
        params,
    })
    .unwrap();
    let mut out = vec![0.0; frames * 2];
    for chunk in out.chunks_mut(2048) {
        stream.wait_buffered((chunk.len() / 2) as u64, Duration::from_secs(5));
        rx.render(chunk);
    }
    tx.collect();
    out
}

#[test]
fn a_streamed_file_plays_exactly_like_the_loaded_one() {
    let s = Sound::stereo(
        (0..24_000)
            .flat_map(|i| {
                let t = i as f32 / RATE as f32;
                [
                    0.4 * (std::f32::consts::TAU * 330.0 * t).sin(),
                    0.2 * (std::f32::consts::TAU * 550.0 * t).sin(),
                ]
            })
            .collect::<Vec<f32>>(),
        RATE,
    );
    let path = temp("stream.wav");
    wav::write_sound(&path, &s, Encoding::Float32).unwrap();
    let stream = Stream::file(&path, RATE, None, 2.0).unwrap();
    let params = Params {
        volume: 0.8,
        pan: 0.3,
        ..Default::default()
    };
    let streamed = render_stream(&stream, params, 30_000);
    let loaded = render_offline(
        RATE,
        8,
        &[(
            0,
            Command::Play {
                id: VoiceId(1),
                sound: s,
                params,
            },
        )],
        30_000,
    );
    assert_eq!(streamed, loaded, "same samples, same gains");
    assert_eq!(stream.underruns(), 0);
    assert!(stream.finished());
    assert_eq!(stream.played(), 24_000);
}

#[test]
fn streams_are_resampled_to_the_mixer() {
    let stream = Stream::file(fixture("tone440.flac"), RATE, None, 1.0).unwrap();
    let out = render_stream(&stream, Params::default(), 30_000);
    let l = channel(&out, 0);
    assert!((dominant(&l[2000..20_000], RATE, 300.0, 600.0, 1.0) - 440.0).abs() <= 1.0);
    assert!((tone(&l[2000..20_000], RATE, 440.0) - 0.5).abs() < 0.02);
    let end = l.iter().rposition(|v| v.abs() > 1e-3).unwrap();
    assert!(
        (end as i64 - 24_000).abs() < 200,
        "0.5 s at 48 kHz, ended at {end}"
    );
}

#[test]
fn looping_streams_keep_going() {
    let s = sine(480.0, 0.5, 0.1, RATE); // exactly 48 cycles: a seamless loop
    let path = temp("loop.wav");
    wav::write_sound(&path, &s, Encoding::Float32).unwrap();
    let stream = Stream::file(&path, RATE, Some(0.0), 0.5).unwrap();
    let out = render_stream(&stream, Params::default(), 48_000);
    let l = channel(&out, 0);
    for k in 0..9 {
        let w = &l[k * 4800 + 200..(k + 1) * 4800];
        assert!((rms(w) - 0.3536).abs() < 0.01, "pass {k}: {}", rms(w));
    }
    assert!(!stream.finished());
    assert_eq!(stream.underruns(), 0);
}

#[test]
fn an_underrun_plays_silence_and_is_counted() {
    let (stream, mut feed) = Stream::manual(RATE, 4096);
    let block: Vec<f32> = (0..100).flat_map(|_| [0.5f32, 0.5]).collect();
    assert_eq!(feed.push(&block), 100);
    let (mut tx, mut rx) = rt_channel(Mixer::new(RATE, 4), 8);
    tx.send(Command::PlayStream {
        id: VoiceId(7),
        stream: stream.clone(),
        params: Params::default(),
    })
    .unwrap();
    let mut out = vec![0.0; 1000];
    rx.render(&mut out);
    // the 64-frame fade-in, then the fed frames at full level, then silence (not garbage)
    assert!((out[2 * 99] - 0.5).abs() < 1e-6);
    assert!(out[200..].iter().all(|v| *v == 0.0));
    assert_eq!(stream.underruns(), 400);
    assert!(rx.mixer().is_playing(VoiceId(7)), "still waiting for more");
    // more arrives: it plays on
    feed.push(&block);
    let mut out = vec![0.0; 200];
    rx.render(&mut out);
    assert!((out[150] - 0.5).abs() < 1e-6);
    // finished and drained: the voice ends, and the feeder hears it was let go
    feed.finish();
    rx.render(&mut vec![0.0; 200]);
    assert!(!rx.mixer().is_playing(VoiceId(7)));
    assert!(tx.collect() >= 1);
}

#[test]
fn a_stream_at_the_wrong_rate_or_played_twice_is_refused() {
    let (stream, _feed) = Stream::manual(44_100, 1024);
    let mut m = Mixer::new(RATE, 4);
    m.apply(Command::PlayStream {
        id: VoiceId(1),
        stream,
        params: Params::default(),
    });
    assert_eq!((m.active_voices(), m.dropped()), (0, 1));
    let (stream, _feed) = Stream::manual(RATE, 1024);
    m.apply(Command::PlayStream {
        id: VoiceId(2),
        stream: stream.clone(),
        params: Params::default(),
    });
    m.apply(Command::PlayStream {
        id: VoiceId(3),
        stream,
        params: Params::default(),
    });
    assert_eq!((m.active_voices(), m.dropped()), (1, 2));
}

#[test]
fn stopping_a_stream_lets_its_producer_go() {
    let (stream, mut feed) = Stream::manual(RATE, 1024);
    feed.push(&[0.1; 400]);
    let (mut tx, mut rx) = rt_channel(Mixer::new(RATE, 4), 8);
    tx.send(Command::PlayStream {
        id: VoiceId(1),
        stream,
        params: Params::default(),
    })
    .unwrap();
    rx.render(&mut vec![0.0; 100]);
    tx.send(Command::Stop {
        id: VoiceId(1),
        fade: 0.0,
    })
    .unwrap();
    rx.render(&mut vec![0.0; 2000]);
    assert!(
        !feed.abandoned(),
        "the reader is parked in the return ring, not freed on the audio thread"
    );
    tx.collect();
    assert!(
        feed.abandoned(),
        "dropped on this thread: the producer sees it"
    );
}

#[test]
fn a_stream_that_breaks_part_way_plays_what_it_could_and_ends() {
    // a FLAC cut off mid-file, and one with garbage over its second half
    let good = std::fs::read(fixture("tone440.flac")).unwrap();
    let cut = temp("cut.flac");
    std::fs::write(&cut, &good[..good.len() * 55 / 100]).unwrap();
    let mangled = temp("mangled.flac");
    let mut bytes = good.clone();
    let half = bytes.len() / 2;
    for (i, b) in bytes[half..].iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(97) ^ 0x5a;
    }
    std::fs::write(&mangled, &bytes).unwrap();
    for path in [cut, mangled] {
        let stream = Stream::file(&path, RATE, None, 1.0).unwrap();
        // longer than the file: the voice must end on its own
        let out = render_stream(&stream, Params::default(), RATE as usize);
        assert!(
            out.iter().all(|v| v.is_finite() && v.abs() <= 1.0),
            "{path:?}: garbage out"
        );
        assert!(stream.finished(), "{path:?}: the worker stopped");
        let start = rms(&out[4_000..12_000]);
        assert!(start > 0.1, "{path:?}: the good part played ({start})");
        assert!(
            out[out.len() - 4_000..].iter().all(|v| *v == 0.0),
            "{path:?}: then silence"
        );
    }
}
