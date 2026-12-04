//! The real device (ignored in CI: runners have no sound card). Run locally with
//! `cargo test -p termarc-audio-cpal -- --ignored`.
#![allow(missing_docs)]

use std::time::{Duration, Instant};

use termarc_audio::realtime::channel;
use termarc_audio::{AudioOutput, Command, Mixer, Params, Pump, Sound, VoiceId};
use termarc_audio_cpal::CpalOutput;

#[test]
#[ignore = "needs a sound device"]
fn the_device_plays_a_tone_through_the_callback() {
    let mut out = CpalOutput::open().expect("a sound device");
    eprintln!("{}", out.name());
    let rate = out.rate();
    let (mut tx, rx) = channel(Mixer::new(rate, 8), 16);
    out.start(rx).expect("stream started");
    let tone = Sound::from_fn(rate, 0.1, |t| {
        0.1 * (std::f32::consts::TAU * 440.0 * t).sin()
    });
    tx.send(Command::Play {
        id: VoiceId(1),
        sound: tone,
        params: Params::default(),
    })
    .unwrap();
    // the tone is handed back only after the callback has rendered all of it
    let start = Instant::now();
    let mut back = 0;
    while back == 0 && start.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
        back += tx.collect();
        assert_eq!(out.pump(Duration::from_millis(20)), Pump::Ok);
    }
    assert_eq!(back, 1, "the device callback rendered the tone");
    eprintln!("rendered and returned after {:?}", start.elapsed());
    let latency = out.latency().expect("the callback measured its latency");
    eprintln!("device latency {latency:?}");
    assert!(latency < Duration::from_millis(200), "{latency:?}");
}
