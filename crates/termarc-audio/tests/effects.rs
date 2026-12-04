//! Effects, the mix and positional sound.
#![allow(missing_docs)]

use termarc_audio::analysis::{brightness, channel, peak, rms};
use termarc_audio::spatial::{gain_and_pan, occlusion_cutoff};
use termarc_audio::synth::Noise;
use termarc_audio::{
    Bus, Command, DuckSettings, Listener, Mixer, Params, ReverbSettings, Sound, Spatial, VoiceId,
    at_frame, render_offline,
};
use termarc_core::Vec2;

const RATE: u32 = 48_000;

fn sine(freq: f32, amp: f32, seconds: f32) -> Sound {
    Sound::from_fn(RATE, seconds, |t| {
        amp * (std::f32::consts::TAU * freq * t).sin()
    })
}

fn noise(amp: f32, seconds: f32, seed: u64) -> Sound {
    let mut n = Noise::new(seed);
    Sound::from_fn(RATE, seconds, move |_| amp * n.white())
}

/// A short burst: 200 samples (longer than a voice's 64-frame fade-in, so it's really heard).
fn click() -> Sound {
    Sound::mono(vec![0.9; 200], RATE)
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
fn the_limiter_never_exceeds_its_ceiling() {
    // eight loud voices summing to about 4
    let mut cmds: Vec<(u64, Command)> = vec![(0, Command::Limiter(Some(0.98)))];
    for i in 0..8 {
        cmds.push((
            i * 1000,
            play(
                i + 1,
                sine(110.0 * (i + 1) as f32, 0.6, 1.0),
                Params::default(),
            ),
        ));
    }
    cmds.push((
        30_000,
        play(
            99,
            click(),
            Params {
                volume: 20.0,
                ..Default::default()
            },
        ),
    ));
    let out = render(&cmds, 1.2);
    assert!(peak(&out) <= 0.98 + 1e-6, "peak {}", peak(&out));
    let unlimited = render(&cmds[1..], 1.2);
    assert!(
        peak(&unlimited) > 2.0,
        "the test really is loud: {}",
        peak(&unlimited)
    );
}

#[test]
fn a_quiet_signal_passes_the_limiter_untouched_but_delayed() {
    let s = sine(440.0, 0.3, 0.5);
    let plain = render(&[(0, play(1, s.clone(), Params::default()))], 0.5);
    let limited = render(
        &[
            (0, Command::Limiter(Some(0.98))),
            (0, play(1, s, Params::default())),
        ],
        0.5,
    );
    let mut m = Mixer::new(RATE, 4);
    m.apply(Command::Limiter(Some(0.98)));
    let lat = m.latency();
    assert_eq!(lat, 72, "1.5 ms at 48 kHz");
    for f in 0..20_000 {
        assert!(
            (limited[(f + lat) * 2] - plain[f * 2]).abs() < 1e-6,
            "frame {f}"
        );
    }
}

#[test]
fn turning_down_for_a_peak_doesnt_click() {
    // a steady tone, then a loud burst on top: the gain glides down before the burst arrives
    let cmds = vec![
        (0, Command::Limiter(Some(0.5))),
        (0, play(1, sine(200.0, 0.4, 1.0), Params::default())),
        (20_000, play(2, sine(200.0, 0.4, 0.3), Params::default())),
    ];
    let out = render(&cmds, 0.8);
    let l = channel(&out, 0);
    let tone_step = 2.0 * std::f32::consts::PI * 200.0 / RATE as f32 * 0.8;
    let worst = l
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(
        worst < tone_step * 1.5,
        "largest step {worst} vs the tones' own {tone_step}"
    );
    assert!(peak(&l) <= 0.5 + 1e-6);
}

#[test]
fn reverb_rings_on_and_decays() {
    let send = Params {
        reverb: 1.0,
        ..Default::default()
    };
    let out = render(&[(0, play(1, noise(0.5, 0.05, 1), send))], 4.0);
    let l = channel(&out, 0);
    let w = |a: f32, b: f32| rms(&l[(a * 48_000.0) as usize..(b * 48_000.0) as usize]);
    let (early, mid, late) = (w(0.1, 0.3), w(0.8, 1.0), w(3.5, 3.9));
    assert!(early > 0.001, "a tail: {early}");
    assert!(
        early > mid * 2.0 && mid > late * 2.0,
        "decaying: {early} {mid} {late}"
    );
    // a bigger room rings longer
    let big = render(
        &[
            (
                0,
                Command::Reverb(ReverbSettings {
                    room: 1.0,
                    ..Default::default()
                }),
            ),
            (0, play(1, noise(0.5, 0.05, 1), send)),
        ],
        4.0,
    );
    let small = render(
        &[
            (
                0,
                Command::Reverb(ReverbSettings {
                    room: 0.2,
                    ..Default::default()
                }),
            ),
            (0, play(1, noise(0.5, 0.05, 1), send)),
        ],
        4.0,
    );
    let tail = |x: &[f32]| rms(&channel(x, 0)[96_000..144_000]);
    assert!(
        tail(&big) > tail(&small) * 3.0,
        "{} vs {}",
        tail(&big),
        tail(&small)
    );
    // without a send the dry signal is untouched
    let dry = render(&[(0, play(1, noise(0.5, 0.05, 1), Params::default()))], 1.0);
    assert!(channel(&dry, 0)[3000..].iter().all(|v| *v == 0.0));
}

#[test]
fn a_bus_delay_echoes() {
    let out = render(
        &[
            (
                0,
                Command::BusDelay {
                    bus: Bus::Sfx,
                    time: 0.25,
                    feedback: 0.5,
                    mix: 0.6,
                },
            ),
            (0, play(1, click(), Params::default())),
        ],
        1.0,
    );
    let l = channel(&out, 0);
    let at = |f: usize| l[f..f + 200].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let t = 12_000;
    assert!(at(t) > 0.1, "first echo at 0.25 s");
    assert!(
        (at(2 * t) / at(t) - 0.5).abs() < 0.05,
        "each echo is half the last"
    );
    assert!(l[300..t - 10].iter().all(|v| *v == 0.0), "silence between");
}

#[test]
fn a_bus_filter_muffles_and_glides() {
    let n = noise(0.4, 2.0, 3);
    let open = render(&[(0, play(1, n.clone(), Params::default()))], 2.0);
    let muffled = render(
        &[
            (
                0,
                Command::BusFilter {
                    bus: Bus::Sfx,
                    cutoff: 400.0,
                    seconds: 0.5,
                },
            ),
            (0, play(1, n.clone(), Params::default())),
        ],
        2.0,
    );
    let b = |x: &[f32], a: usize, z: usize| brightness(&channel(x, 0)[a..z], RATE, 3000.0);
    assert!(b(&muffled, 48_000, 90_000) < b(&open, 48_000, 90_000) * 0.2);
    // halfway through the glide it's partly muffled
    let mid = b(&muffled, 10_000, 14_000);
    assert!(mid < b(&open, 10_000, 14_000) && mid > b(&muffled, 48_000, 90_000));
    // another bus is untouched
    let other = render(
        &[
            (
                0,
                Command::BusFilter {
                    bus: Bus::Music,
                    cutoff: 400.0,
                    seconds: 0.0,
                },
            ),
            (0, play(1, n, Params::default())),
        ],
        2.0,
    );
    assert_eq!(other, open);
}

#[test]
fn music_ducks_under_loud_effects() {
    let music = Params {
        bus: Bus::Music,
        looped: true,
        ..Default::default()
    };
    let duck = DuckSettings {
        amount: 0.6,
        threshold: 0.1,
        attack: 0.01,
        release: 0.3,
    };
    let cmds = vec![
        (0, Command::Ducking(duck)),
        (0, play(1, sine(200.0, 0.3, 1.0), music)),
        (48_000, play(2, noise(0.8, 0.5, 4), Params::default())),
    ];
    let with = render(&cmds, 3.0);
    let without = render(&cmds[1..], 3.0);
    // the music alone: compare the mix minus the effect = the music's level
    let music_level = |x: &[f32], a: usize, b: usize| {
        let effect = render(&cmds[2..], 3.0);
        let diff: Vec<f32> = x[a * 2..b * 2]
            .iter()
            .zip(&effect[a * 2..b * 2])
            .map(|(m, e)| m - e)
            .collect();
        rms(&diff)
    };
    let before = music_level(&with, 20_000, 46_000);
    let during = music_level(&with, 55_000, 70_000);
    let after = music_level(&with, 120_000, 140_000);
    assert!(
        (during / before - 0.4).abs() < 0.08,
        "ducked to about 40%: {}",
        during / before
    );
    assert!(
        (after / before - 1.0).abs() < 0.05,
        "back after the release: {}",
        after / before
    );
    assert!(
        (music_level(&without, 55_000, 70_000) / before - 1.0).abs() < 0.02,
        "no ducking unless asked"
    );
}

#[test]
fn spatial_gain_and_pan() {
    let l = Listener::new(Vec2::new(0.0, 0.0), 0.0); // facing +x, y up: +y is left
    let at = |x, y| gain_and_pan(&l, &Spatial::at(Vec2::new(x, y)));
    assert_eq!(at(0.5, 0.0), (1.0, 0.0), "inside near: full, centred ahead");
    let (g_left, p_left) = at(0.0, 5.0);
    let (g_right, p_right) = at(0.0, -5.0);
    assert!(p_left < -0.99 && p_right > 0.99, "{p_left} {p_right}");
    assert!((g_left - g_right).abs() < 1e-6, "mirror symmetric");
    // monotonic with distance, and silent beyond far
    let mut last = f32::MAX;
    for d in [1.0, 2.0, 4.0, 8.0, 14.0, 20.0, 26.0, 29.0] {
        let (g, _) = at(d, 0.0);
        assert!(g < last || d == 1.0, "{d}: {g}");
        last = g;
    }
    assert_eq!(at(31.0, 0.0).0, 0.0);
    // behind is a bit quieter than ahead at the same distance
    assert!(at(-4.0, 0.0).0 < at(4.0, 0.0).0);
    // screen axes flip left/right: +y is down, which is to the right of facing +x
    let s = Listener::screen(Vec2::new(0.0, 0.0), 0.0);
    assert!(gain_and_pan(&s, &Spatial::at(Vec2::new(0.0, 5.0))).1 > 0.99);
    assert!(occlusion_cutoff(0.0) >= 19_999.0 && occlusion_cutoff(1.0) <= 501.0);
}

#[test]
fn positional_voices_are_panned_attenuated_and_muffled() {
    let n = noise(0.3, 1.0, 5);
    let lis = Command::Listener(Listener::new(Vec2::new(0.0, 0.0), 0.0));
    let at = |pos: Vec2, occ: f32| {
        render(
            &[
                (0, lis.clone()),
                (
                    0,
                    play(
                        1,
                        n.clone(),
                        Params {
                            spatial: Some(Spatial::at(pos).occluded(occ)),
                            ..Default::default()
                        },
                    ),
                ),
            ],
            1.0,
        )
    };
    let left = at(Vec2::new(0.0, 3.0), 0.0);
    let (ll, lr) = (rms(&channel(&left, 0)), rms(&channel(&left, 1)));
    assert!(ll > lr * 4.0, "left louder in the left channel: {ll} {lr}");
    let right = at(Vec2::new(0.0, -3.0), 0.0);
    assert!((rms(&channel(&right, 1)) - ll).abs() < 1e-4, "mirror image");
    let near = rms(&at(Vec2::new(2.0, 0.0), 0.0));
    let far = rms(&at(Vec2::new(10.0, 0.0), 0.0));
    assert!(near > far * 3.0);
    let clear = at(Vec2::new(3.0, 0.0), 0.0);
    let walled = at(Vec2::new(3.0, 0.0), 1.0);
    assert!(rms(&walled) < rms(&clear) * 0.6);
    let bright = |x: &[f32]| brightness(&channel(x, 0)[2000..], RATE, 2000.0);
    assert!(
        bright(&walled) < bright(&clear) * 0.3,
        "{} vs {}",
        bright(&walled),
        bright(&clear)
    );
}

#[test]
fn moving_sources_and_listeners_glide() {
    let lis = Command::Listener(Listener::new(Vec2::new(0.0, 0.0), 0.0));
    let tone = sine(300.0, 0.3, 2.0);
    let sp = Params {
        spatial: Some(Spatial::at(Vec2::new(0.0, 4.0))),
        ..Default::default()
    };
    let out = render(
        &[
            (0, lis),
            (0, play(1, tone, sp)),
            (
                48_000,
                Command::Position {
                    id: VoiceId(1),
                    pos: Vec2::new(0.0, -4.0),
                },
            ),
        ],
        2.0,
    );
    let l = channel(&out, 0);
    let r = channel(&out, 1);
    assert!(
        rms(&l[10_000..40_000]) > rms(&r[10_000..40_000]) * 4.0,
        "starts left"
    );
    assert!(
        rms(&r[60_000..90_000]) > rms(&l[60_000..90_000]) * 4.0,
        "moves right"
    );
    // the move is a glide over a block, not a jump
    let worst = l
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(worst < 0.1, "{worst}");
    // turning the listener around swaps the sides
    let turned = render(
        &[
            (
                0,
                Command::Listener(Listener::new(Vec2::new(0.0, 0.0), std::f32::consts::PI)),
            ),
            (
                0,
                play(
                    1,
                    sine(300.0, 0.3, 1.0),
                    Params {
                        spatial: Some(Spatial::at(Vec2::new(0.0, 4.0))),
                        ..Default::default()
                    },
                ),
            ),
        ],
        1.0,
    );
    assert!(rms(&channel(&turned, 1)) > rms(&channel(&turned, 0)) * 4.0);
}

#[test]
fn effects_at_rest_leave_the_mix_bit_exact() {
    // reverb settings, a closed delay and an open filter change nothing until used
    let cmds = vec![
        (0, Command::Reverb(ReverbSettings::default())),
        (
            0,
            Command::BusDelay {
                bus: Bus::Sfx,
                time: 0.3,
                feedback: 0.4,
                mix: 0.0,
            },
        ),
        (
            0,
            Command::BusFilter {
                bus: Bus::Sfx,
                cutoff: 20_000.0,
                seconds: 0.0,
            },
        ),
        (0, Command::Ducking(DuckSettings::default())),
        (0, play(1, sine(500.0, 0.4, 0.5), Params::default())),
    ];
    let plain = render(&cmds[4..], 0.5);
    assert_eq!(render(&cmds, 0.5), plain);
}
