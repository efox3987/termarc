//! The mixer: sums, pan, pitch, loops, clicks, stealing, buses, determinism.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_audio::analysis::{channel, dominant, max_step, onset, peak, rms, tone};
use termarc_audio::wav::{self, Encoding};
use termarc_audio::{
    Bus, Command, LoopRange, Mixer, Params, Sound, Tween, VoiceId, at_frame, render_offline,
};

const RATE: u32 = 48_000;

fn sine(freq: f32, amp: f32, seconds: f32) -> Sound {
    Sound::from_fn(RATE, seconds, |t| {
        amp * (2.0 * std::f32::consts::PI * freq * t).sin()
    })
}

fn dc(v: f32, seconds: f32) -> Sound {
    Sound::from_fn(RATE, seconds, |_| v)
}

fn play(id: u64, sound: Sound, params: Params) -> Command {
    Command::Play {
        id: VoiceId(id),
        sound,
        params,
    }
}

fn render(cmds: &[(u64, Command)], seconds: f32) -> Vec<f32> {
    render_offline(RATE, 32, cmds, at_frame(seconds, RATE) as usize)
}

#[test]
fn voices_sum_exactly_after_the_fade_in() {
    let out = render(
        &[
            (0, play(1, dc(0.25, 1.0), Params::default())),
            (0, play(2, dc(0.5, 1.0), Params::default())),
        ],
        0.5,
    );
    // past the 64-frame fade-in, centre-panned mono is unity in both channels
    for f in 100..1000 {
        assert!(
            (out[f * 2] - 0.75).abs() < 1e-6,
            "frame {f}: {}",
            out[f * 2]
        );
        assert!((out[f * 2 + 1] - 0.75).abs() < 1e-6);
    }
    // the fade-in itself rises monotonically from 0
    let l = channel(&out, 0);
    assert!(l[0].abs() < 0.02);
    assert!(l[..64].windows(2).all(|w| w[1] >= w[0]));
}

#[test]
fn equal_power_pan() {
    for pan in [-1.0, -0.6, -0.2, 0.0, 0.3, 0.75, 1.0] {
        let out = render(
            &[(
                0,
                play(
                    1,
                    dc(0.5, 1.0),
                    Params {
                        pan,
                        ..Default::default()
                    },
                ),
            )],
            0.1,
        );
        let (l, r) = (out[2000], out[2001]);
        // constant power: l² + r² is the same at every pan (2 × 0.5² with unity at centre)
        assert!((l * l + r * r - 0.5).abs() < 1e-5, "pan {pan}: {l} {r}");
        if pan < 0.0 {
            assert!(l > r);
        }
        if pan > 0.0 {
            assert!(r > l);
        }
    }
    let hard_left = render(
        &[(
            0,
            play(
                1,
                dc(0.5, 1.0),
                Params {
                    pan: -1.0,
                    ..Default::default()
                },
            ),
        )],
        0.1,
    );
    assert!(
        hard_left[2001].abs() < 1e-6,
        "hard left is silent on the right"
    );
}

#[test]
fn stereo_sounds_keep_their_channels() {
    let s: Vec<f32> = (0..4800).flat_map(|_| [0.4, -0.2]).collect();
    let out = render(
        &[(0, play(1, Sound::stereo(s, RATE), Params::default()))],
        0.05,
    );
    assert!((out[1000] - 0.4).abs() < 1e-6 && (out[1001] + 0.2).abs() < 1e-6);
    // panned right, the left channel turns down
    let s: Vec<f32> = (0..4800).flat_map(|_| [0.4, 0.4]).collect();
    let out = render(
        &[(
            0,
            play(
                1,
                Sound::stereo(s, RATE),
                Params {
                    pan: 0.5,
                    ..Default::default()
                },
            ),
        )],
        0.05,
    );
    assert!((out[1000] - 0.2).abs() < 1e-6 && (out[1001] - 0.4).abs() < 1e-6);
}

#[test]
fn pitch_changes_frequency_and_length() {
    let s = sine(440.0, 0.5, 0.5);
    for pitch in [0.5, 1.0, 2.0, 1.5] {
        let out = render(
            &[(
                0,
                play(
                    1,
                    s.clone(),
                    Params {
                        pitch,
                        ..Default::default()
                    },
                ),
            )],
            1.2,
        );
        let l = channel(&out, 0);
        let f = dominant(&l[1000..10_000], RATE, 100.0, 1000.0, 1.0);
        assert!((f - 440.0 * pitch).abs() <= 2.0, "pitch {pitch}: {f} Hz");
        // the sound lasts 0.5 s / pitch
        let last = l.iter().rposition(|v| v.abs() > 1e-3).unwrap();
        let want = 0.5 / pitch * RATE as f32;
        assert!(
            (last as f32 - want).abs() < 60.0,
            "pitch {pitch}: ends at {last}, want {want}"
        );
    }
}

#[test]
fn sounds_at_another_rate_play_at_their_own_speed() {
    let s22 = Sound::from_fn(22_050, 0.5, |t| {
        0.5 * (2.0 * std::f32::consts::PI * 300.0 * t).sin()
    });
    let out = render(&[(0, play(1, s22, Params::default()))], 0.6);
    let l = channel(&out, 0);
    assert!((dominant(&l[2000..20_000], RATE, 100.0, 600.0, 1.0) - 300.0).abs() <= 1.0);
}

#[test]
fn resampling_on_load_keeps_the_tone() {
    let s = sine(1000.0, 0.5, 0.25);
    for rate in [44_100, 22_050, 96_000] {
        let r = s.resampled(rate);
        assert_eq!(r.rate(), rate);
        assert!((r.duration() - 0.25).abs() < 0.001);
        let x = &r.samples()[r.frames() / 4..r.frames() * 3 / 4];
        assert!(
            (tone(x, rate, 1000.0) - 0.5).abs() < 0.01,
            "{rate}: {}",
            tone(x, rate, 1000.0)
        );
    }
    // downsampling removes what the new rate can't hold (no aliasing)
    let high = sine(15_000.0, 0.5, 0.25);
    let down = high.resampled(22_050);
    let x = &down.samples()[1000..4000];
    assert!(
        rms(x) < 0.02,
        "15 kHz should vanish at 22.05 kHz, rms {}",
        rms(x)
    );
}

#[test]
fn loops_are_seamless() {
    // exactly 100 cycles of 480 Hz in 0.2083 s: the loop joins without a step
    let n = 10_000;
    let s = Sound::mono(
        (0..n)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * i as f32 * 48.0 / 10_000.0 * 10.0).sin())
            .collect::<Vec<_>>(),
        RATE,
    );
    let out = render(
        &[(
            0,
            play(
                1,
                s,
                Params {
                    looped: true,
                    ..Default::default()
                },
            ),
        )],
        1.0,
    );
    let l = channel(&out, 0);
    assert!(
        rms(&l[40_000..48_000]) > 0.3,
        "still playing after five passes"
    );
    let normal_step = max_step(&l[200..9_000]);
    assert!(
        max_step(&l[200..]) <= normal_step * 1.01 + 1e-6,
        "a click at the loop point"
    );
    // a loop region: an intro then a repeating tail
    let intro_then_tail: Vec<f32> = (0..2000)
        .map(|i| if i < 1000 { 0.9 } else { 0.1 })
        .collect();
    let s = Sound::mono(intro_then_tail, RATE).with_loop(LoopRange {
        start: 1000,
        end: 2000,
    });
    let out = render(
        &[(
            0,
            play(
                1,
                s,
                Params {
                    looped: true,
                    ..Default::default()
                },
            ),
        )],
        0.2,
    );
    let l = channel(&out, 0);
    assert!((l[500] - 0.9).abs() < 1e-5);
    assert!(
        l[1500..9000].iter().all(|v| (v - 0.1).abs() < 1e-5),
        "the intro never repeats"
    );
}

#[test]
fn stopping_fades_without_a_click() {
    let s = sine(2000.0, 0.8, 2.0);
    let stop_at = at_frame(0.25, RATE);
    let out = render(
        &[
            (0, play(1, s.clone(), Params::default())),
            (
                stop_at,
                Command::Stop {
                    id: VoiceId(1),
                    fade: 0.0,
                },
            ),
        ],
        0.5,
    );
    let l = channel(&out, 0);
    let playing_step = max_step(&l[1000..stop_at as usize]);
    let around_stop = max_step(&l[stop_at as usize - 10..]);
    assert!(
        around_stop <= playing_step * 1.05,
        "stop clicked: {around_stop} vs {playing_step}"
    );
    assert!(
        peak(&l[stop_at as usize + 300..]) == 0.0,
        "silent after the 5 ms minimum fade"
    );
    // a long fade is a ramp of the right length
    let out = render(
        &[
            (0, play(1, dc(0.5, 2.0), Params::default())),
            (
                4800,
                Command::Stop {
                    id: VoiceId(1),
                    fade: 0.1,
                },
            ),
        ],
        0.3,
    );
    let l = channel(&out, 0);
    assert!(
        (l[4800 + 2400] - 0.25).abs() < 0.01,
        "halfway down the 0.1 s fade"
    );
    assert_eq!(l[4800 + 4801], 0.0);
}

#[test]
fn tweens_move_smoothly() {
    let out = render(
        &[
            (0, play(1, dc(1.0, 2.0), Params::default())),
            (
                1000,
                Command::Set {
                    id: VoiceId(1),
                    tween: Tween::volume(0.0, 0.1),
                },
            ),
        ],
        0.2,
    );
    let l = channel(&out, 0);
    assert!((l[1000 + 2400] - 0.5).abs() < 0.01);
    assert!(l[1000 + 4800].abs() < 1e-6);
    assert!(l[1000..1000 + 4800].windows(2).all(|w| w[1] <= w[0] + 1e-7));
    // pitch glide: frequency at the end is the target
    let out = render(
        &[
            (0, play(1, sine(200.0, 0.5, 3.0), Params::default())),
            (
                0,
                Command::Set {
                    id: VoiceId(1),
                    tween: Tween::pitch(2.0, 0.5),
                },
            ),
        ],
        1.5,
    );
    let l = channel(&out, 0);
    assert!((dominant(&l[40_000..60_000], RATE, 100.0, 800.0, 1.0) - 400.0).abs() <= 2.0);
}

#[test]
fn delays_are_sample_accurate() {
    for delay in [0.0, 0.01, 0.123_456] {
        let out = render(
            &[(
                0,
                play(
                    1,
                    dc(0.5, 0.2),
                    Params {
                        delay,
                        ..Default::default()
                    },
                ),
            )],
            0.5,
        );
        let start = onset(&channel(&out, 0), 0.0).unwrap();
        assert_eq!(start as u64, at_frame(delay, RATE), "delay {delay}");
    }
    // commands offline land exactly on their frame, between blocks or not
    for at in [0u64, 1, 255, 256, 257, 1000, 12_345] {
        let out = render(&[(at, play(1, dc(0.5, 0.1), Params::default()))], 0.5);
        assert_eq!(onset(&channel(&out, 0), 0.0).unwrap() as u64, at, "at {at}");
    }
}

#[test]
fn buses_and_master_scale() {
    let out = render(
        &[
            (
                0,
                play(
                    1,
                    dc(0.5, 1.0),
                    Params {
                        bus: Bus::Music,
                        ..Default::default()
                    },
                ),
            ),
            (
                0,
                play(
                    2,
                    dc(0.25, 1.0),
                    Params {
                        bus: Bus::Sfx,
                        ..Default::default()
                    },
                ),
            ),
            (
                0,
                Command::BusVolume {
                    bus: Bus::Music,
                    volume: 0.5,
                    seconds: 0.0,
                },
            ),
            (
                0,
                Command::MasterVolume {
                    volume: 0.5,
                    seconds: 0.0,
                },
            ),
        ],
        0.1,
    );
    assert!((out[2000] - (0.5 * 0.5 + 0.25) * 0.5).abs() < 1e-6);
}

#[test]
fn a_full_pool_steals_the_quietest_lowest_priority_voice() {
    let mut m = Mixer::new(RATE, 3);
    let p = |volume, priority| Params {
        volume,
        priority,
        ..Default::default()
    };
    m.apply(play(1, dc(0.1, 5.0), p(1.0, 100)));
    m.apply(play(2, dc(0.1, 5.0), p(0.2, 100)));
    m.apply(play(3, dc(0.1, 5.0), p(1.0, 200)));
    let mut buf = vec![0.0; 512];
    m.render(&mut buf);
    // equal priority to the low ones: the quieter (2) goes
    m.apply(play(4, dc(0.1, 5.0), p(1.0, 100)));
    assert!(!m.is_playing(VoiceId(2)) && m.is_playing(VoiceId(4)));
    assert_eq!(m.stolen(), 1);
    // lower than everything: dropped
    m.apply(play(5, dc(0.1, 5.0), p(1.0, 10)));
    assert!(!m.is_playing(VoiceId(5)));
    assert_eq!(m.dropped(), 1);
    // the same id replaces in place
    m.apply(play(3, dc(0.1, 5.0), p(1.0, 200)));
    assert_eq!(m.active_voices(), 3);
    // finished voices free their slot
    let mut m = Mixer::new(RATE, 2);
    m.apply(play(1, dc(0.1, 0.01), Params::default()));
    m.render(&mut vec![0.0; 2 * 1000]);
    assert_eq!(m.active_voices(), 0);
}

#[test]
fn the_same_commands_give_the_same_samples() {
    let cmds = vec![
        (
            0,
            play(
                1,
                sine(330.0, 0.3, 1.0),
                Params {
                    pan: -0.3,
                    pitch: 1.1,
                    ..Default::default()
                },
            ),
        ),
        (
            777,
            play(
                2,
                sine(550.0, 0.3, 0.4),
                Params {
                    looped: true,
                    ..Default::default()
                },
            ),
        ),
        (
            5000,
            Command::Set {
                id: VoiceId(1),
                tween: Tween::pan(0.8, 0.2),
            },
        ),
        (
            9000,
            Command::Stop {
                id: VoiceId(2),
                fade: 0.05,
            },
        ),
    ];
    let a = render(&cmds, 0.6);
    let b = render(&cmds, 0.6);
    assert_eq!(
        a.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
        b.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
    );
    // and the block size used by the real-time path doesn't matter
    let mut m = Mixer::new(RATE, 32);
    let mut live = vec![0.0; a.len()];
    let mut at = 0usize;
    let mut pending: Vec<_> = cmds.clone();
    let mut chunk = 37usize;
    while at < live.len() / 2 {
        let until = (at + chunk).min(live.len() / 2);
        // commands whose frame falls in this chunk are applied at its start in the live
        // path; offline is exact. Only compare when commands sit on chunk starts:
        pending.retain(|(f, c)| {
            if (*f as usize) <= at {
                m.apply(c.clone());
                false
            } else {
                true
            }
        });
        let next_cmd = pending
            .iter()
            .map(|(f, _)| *f as usize)
            .min()
            .unwrap_or(usize::MAX);
        let until = until.min(next_cmd.max(at + 1));
        m.render(&mut live[at * 2..until * 2]);
        at = until;
        chunk = chunk * 7 % 613 + 1;
    }
    assert_eq!(live, a, "chunking changes nothing");
}

#[test]
fn wav_round_trips() {
    let s = sine(440.0, 0.7, 0.1);
    let bytes = wav::encode(s.samples(), 1, RATE, Encoding::Float32);
    let back = wav::decode(&bytes).unwrap();
    assert_eq!(back, s);
    let bytes = wav::encode(s.samples(), 1, RATE, Encoding::Pcm16);
    let back = wav::decode(&bytes).unwrap();
    assert_eq!(back.frames(), s.frames());
    assert!(
        back.samples()
            .iter()
            .zip(s.samples())
            .all(|(a, b)| (a - b).abs() < 1.0 / 16_000.0)
    );
    let st: Vec<f32> = (0..200).map(|i| (i as f32 / 200.0) - 0.5).collect();
    let back = wav::decode(&wav::encode(&st, 2, 22_050, Encoding::Float32)).unwrap();
    assert_eq!(
        (back.channels(), back.rate(), back.frames()),
        (2, 22_050, 100)
    );
    assert!(wav::decode(b"RIFF....WAVEjunk").is_err());
    assert!(wav::decode(&[]).is_err());
}

#[derive(Debug, Clone)]
enum Op {
    Play(u8, f32, f32, f32, bool, u8, f32),
    Stop(u8, f32),
    Set(u8, u8, f32, f32),
    Bus(u8, f32, f32),
    Render(u16),
}

fn op() -> impl Strategy<Value = Op> {
    let f = || {
        prop_oneof![
            Just(f32::NAN),
            Just(f32::INFINITY),
            Just(-1e9f32),
            -4.0f32..4.0,
            Just(0.0f32)
        ]
    };
    prop_oneof![
        (0u8..12, f(), f(), f(), any::<bool>(), any::<u8>(), f())
            .prop_map(|(a, b, c, d, e, g, h)| Op::Play(a, b, c, d, e, g, h)),
        (0u8..12, f()).prop_map(|(a, b)| Op::Stop(a, b)),
        (0u8..12, 0u8..3, f(), f()).prop_map(|(a, b, c, d)| Op::Set(a, b, c, d)),
        (0u8..4, f(), f()).prop_map(|(a, b, c)| Op::Bus(a, b, c)),
        (1u16..2000).prop_map(Op::Render),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]
    #[test]
    fn any_command_stream_stays_finite_and_bounded(ops in prop::collection::vec(op(), 1..60)) {
        let sounds = [dc(0.5, 0.05), sine(300.0, 0.9, 0.2), Sound::stereo(vec![0.3f32; 400], 11_025)];
        let mut m = Mixer::new(RATE, 6);
        let mut buf = vec![0.0f32; 4000];
        for o in ops {
            match o {
                Op::Play(id, volume, pan, pitch, looped, priority, delay) => m.apply(play(
                    u64::from(id),
                    sounds[usize::from(id) % 3].clone(),
                    Params { bus: Bus::ALL[usize::from(id) % 4], volume: volume.min(2.0), pan, pitch, looped, priority, delay: delay.min(0.05), ..Default::default() },
                )),
                Op::Stop(id, fade) => m.apply(Command::Stop { id: VoiceId(u64::from(id)), fade: fade.min(0.05) }),
                Op::Set(id, t, v, s) => {
                    let tween = match t { 0 => Tween::volume(v.min(2.0), s), 1 => Tween::pan(v, s), _ => Tween::pitch(v, s) };
                    m.apply(Command::Set { id: VoiceId(u64::from(id)), tween });
                }
                Op::Bus(b, v, s) => m.apply(Command::BusVolume { bus: Bus::ALL[usize::from(b)], volume: v.min(2.0), seconds: s }),
                Op::Render(n) => {
                    let n = usize::from(n).min(2000);
                    m.render(&mut buf[..n * 2]);
                    prop_assert!(buf[..n * 2].iter().all(|s| s.is_finite()));
                    // 6 voices × gain ≤ 2 × √2 pan × bus ≤ 2 × sample ≤ 0.9
                    prop_assert!(peak(&buf[..n * 2]) <= 6.0 * 2.0 * 1.4143 * 2.0 * 0.9 + 1e-3);
                }
            }
            prop_assert!(m.active_voices() <= 6);
        }
    }
}
