//! The real-time channel: commands across the ring, sounds handed back, full rings.
#![allow(missing_docs)]

use std::sync::Arc;

use termarc_audio::realtime::channel;
use termarc_audio::{Command, Mixer, Params, Sound, VoiceId, render_offline};

const RATE: u32 = 48_000;

fn play(id: u64, sound: &Sound) -> Command {
    Command::Play {
        id: VoiceId(id),
        sound: sound.clone(),
        params: Params::default(),
    }
}

#[test]
fn the_ring_path_equals_the_offline_mixer() {
    let s = Sound::from_fn(RATE, 0.3, |t| (t * 2000.0).sin() * 0.3);
    let (mut tx, mut rx) = channel(Mixer::new(RATE, 16), 64);
    let mut out = vec![0.0f32; 2 * 48_000];
    let mut log = Vec::new();
    // commands sent between callbacks of uneven size
    let sizes = [256usize, 480, 128, 1000, 64];
    let mut at = 0;
    let mut k = 0;
    while at < 48_000 {
        if k % 3 == 0 {
            tx.send(play(k as u64, &s)).unwrap();
        }
        let n = sizes[k % sizes.len()].min(48_000 - at);
        rx.render_logged(&mut out[at * 2..(at + n) * 2], &mut log);
        at += n;
        k += 1;
    }
    let cmds: Vec<(u64, Command)> = log.iter().map(|l| (l.frame, l.command.clone())).collect();
    assert_eq!(out, render_offline(RATE, 16, &cmds, 48_000));
}

#[test]
fn finished_sounds_come_back_to_the_game_thread() {
    let s = Sound::silence(RATE, 0.01);
    let samples = Arc::<[f32]>::from(s.samples());
    let s = Sound::mono(samples.clone(), RATE);
    let (mut tx, mut rx) = channel(Mixer::new(RATE, 4), 16);
    for i in 0..4 {
        tx.send(play(i, &s)).unwrap();
    }
    drop(s);
    let mut out = vec![0.0; 2 * 2000];
    rx.render(&mut out);
    assert_eq!(rx.mixer().active_voices(), 0, "all four finished");
    // the audio side holds none of them now: they're in the return ring
    assert_eq!(tx.collect(), 4);
    assert_eq!(Arc::strong_count(&samples), 1, "only our copy is left");
}

#[test]
fn a_full_command_ring_refuses_without_blocking() {
    let s = Sound::silence(RATE, 0.01);
    let (mut tx, _rx) = channel(Mixer::new(RATE, 4), 3);
    assert!(tx.send(play(1, &s)).is_ok());
    assert!(tx.send(play(2, &s)).is_ok());
    assert!(tx.send(play(3, &s)).is_ok());
    assert_eq!(tx.free(), 0);
    match tx.send(Command::Stop {
        id: VoiceId(1),
        fade: 0.0,
    }) {
        Err(Command::Stop { id, .. }) => assert_eq!(id, VoiceId(1), "handed back intact"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn discarding_returns_sounds_too() {
    let s = Sound::silence(RATE, 0.01);
    let (mut tx, mut rx) = channel(Mixer::new(RATE, 4), 8);
    for i in 0..5 {
        tx.send(play(i, &s)).unwrap();
    }
    rx.discard();
    assert_eq!(tx.collect(), 5);
    assert_eq!(rx.mixer().active_voices(), 0);
}
