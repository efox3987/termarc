//! Synthesis: oscillators, envelopes, filters, recipes, presets and the text form.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_audio::analysis::{brightness, dominant, max_step, peak, rms, tone};
use termarc_audio::synth::{
    Adsr, Envelope, FilterKind, Noise, Osc, Svf, Wave, midi_to_hz, transpose,
};
use termarc_audio::{Preset, Sfx};

const RATE: u32 = 48_000;

fn run(osc: &mut Osc, freq: f32, n: usize) -> Vec<f32> {
    (0..n).map(|_| osc.next(freq)).collect()
}

#[test]
fn oscillators_have_the_right_shape_and_pitch() {
    // sine: analytic
    let mut o = Osc::new(Wave::Sine, RATE, 0);
    let s = run(&mut o, 1000.0, 480);
    for (i, v) in s.iter().enumerate() {
        let want = (std::f32::consts::TAU * 1000.0 * i as f32 / RATE as f32).sin();
        assert!((v - want).abs() < 1e-3, "sample {i}");
    }
    // every periodic wave is at its pitch, within -1..1 (+ a little PolyBLEP overshoot)
    for wave in [Wave::Sine, Wave::Square, Wave::Saw, Wave::Triangle] {
        let mut o = Osc::new(wave, RATE, 0);
        let s = run(&mut o, 440.0, 24_000);
        assert!(peak(&s) <= 1.1, "{wave:?}");
        let f = dominant(&s, RATE, 200.0, 1000.0, 1.0);
        assert!((f - 440.0).abs() <= 1.0, "{wave:?}: {f}");
    }
    // a square's mean is set by its duty
    let mut o = Osc::new(Wave::Square, RATE, 0);
    o.duty = 0.25;
    let s = run(&mut o, 100.0, 48_000);
    let mean = s.iter().sum::<f32>() / s.len() as f32;
    assert!((mean - -0.5).abs() < 0.01, "25% duty mean {mean}");
    // RMS of the classic shapes: sine 1/√2, square 1, saw and triangle 1/√3
    for (wave, want) in [
        (Wave::Sine, std::f32::consts::FRAC_1_SQRT_2),
        (Wave::Square, 1.0),
        (Wave::Saw, 0.5774),
        (Wave::Triangle, 0.5774),
    ] {
        let mut o = Osc::new(wave, RATE, 0);
        let r = rms(&run(&mut o, 100.0, 48_000));
        assert!((r - want).abs() < 0.02, "{wave:?} rms {r}");
    }
}

#[test]
fn band_limiting_keeps_high_notes_clean() {
    // a naive 5 kHz saw at 48 kHz folds energy below the fundamental; PolyBLEP keeps it small
    let mut o = Osc::new(Wave::Saw, RATE, 0);
    let s = run(&mut o, 5003.0, 48_000);
    let fundamental = tone(&s, RATE, 5003.0);
    // the first alias of the 5th harmonic (25015 Hz) folds to 48000-25015 = 22985; the 10th
    // harmonic folds to 50030-48000 = 2030 Hz, below the fundamental, where nothing belongs
    let alias = tone(&s, RATE, 2030.0);
    assert!(alias < fundamental * 0.02, "alias {alias} vs {fundamental}");
}

#[test]
fn noise_is_seeded_and_pink_is_darker() {
    let a: Vec<f32> = {
        let mut n = Noise::new(7);
        (0..1000).map(|_| n.white()).collect()
    };
    let b: Vec<f32> = {
        let mut n = Noise::new(7);
        (0..1000).map(|_| n.white()).collect()
    };
    let c: Vec<f32> = {
        let mut n = Noise::new(8);
        (0..1000).map(|_| n.white()).collect()
    };
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(peak(&a) <= 1.0);
    let w: Vec<f32> = {
        let mut n = Noise::new(1);
        (0..48_000).map(|_| n.white()).collect()
    };
    let p: Vec<f32> = {
        let mut n = Noise::new(1);
        (0..48_000).map(|_| n.pink()).collect()
    };
    assert!(peak(&p) < 1.2);
    assert!(brightness(&p, RATE, 4000.0) < brightness(&w, RATE, 4000.0) * 0.7);
}

#[test]
fn envelope_stages_have_their_lengths_and_levels() {
    let adsr = Adsr {
        attack: 0.01,
        decay: 0.02,
        sustain: 0.5,
        release: 0.05,
    };
    let mut e = Envelope::new(adsr, RATE);
    let lv: Vec<f32> = (0..2400).map(|_| e.tick()).collect();
    assert!(
        (lv[479] - 1.0).abs() < 0.01,
        "peak after 10 ms: {}",
        lv[479]
    );
    assert!(
        (lv[480 + 959] - 0.5).abs() < 0.01,
        "sustain after decay: {}",
        lv[1439]
    );
    assert!(
        (lv[2399] - 0.5).abs() < 1e-6,
        "holds while the gate is open"
    );
    e.release();
    let rel: Vec<f32> = (0..2400).map(|_| e.tick()).collect();
    assert!(
        rel[2397] > 0.0 && rel[2399] == 0.0,
        "released over 50 ms (2400 frames)"
    );
    assert!(e.done());
    // releasing during the attack falls from where it was
    let mut e = Envelope::new(adsr, RATE);
    for _ in 0..240 {
        e.tick();
    }
    let at = e.level();
    e.release();
    assert!(e.tick() < at);
}

#[test]
fn filters_pass_and_stop_where_they_should() {
    let gain = |kind, f: f32, cutoff: f32| {
        let mut flt = Svf::new(kind, RATE);
        let mut o = Osc::new(Wave::Sine, RATE, 0);
        let y: Vec<f32> = (0..48_000)
            .map(|_| flt.next(o.next(f), cutoff, 0.707))
            .collect();
        rms(&y[4800..]) / std::f32::consts::FRAC_1_SQRT_2
    };
    // a 2-pole low-pass: flat below, -3 dB at cutoff, -12 dB/octave above
    assert!((gain(FilterKind::LowPass, 100.0, 1000.0) - 1.0).abs() < 0.02);
    assert!((gain(FilterKind::LowPass, 1000.0, 1000.0) - 0.707).abs() < 0.03);
    assert!(gain(FilterKind::LowPass, 8000.0, 1000.0) < 0.03);
    assert!(gain(FilterKind::HighPass, 100.0, 1000.0) < 0.02);
    assert!((gain(FilterKind::HighPass, 10_000.0, 1000.0) - 1.0).abs() < 0.03);
    let band = gain(FilterKind::BandPass, 1000.0, 1000.0);
    assert!(band > gain(FilterKind::BandPass, 200.0, 1000.0) * 3.0);
    assert!((gain(FilterKind::Off, 3000.0, 100.0) - 1.0).abs() < 0.01);
    // a cutoff swept fast and far stays stable
    let mut flt = Svf::new(FilterKind::LowPass, RATE);
    let mut n = Noise::new(3);
    for i in 0..48_000 {
        let cut = 20.0 + 20_000.0 * ((i as f32 * 0.01).sin() * 0.5 + 0.5);
        let y = flt.next(n.white(), cut, 8.0);
        assert!(y.is_finite() && y.abs() < 20.0);
    }
}

#[test]
fn pitch_helpers() {
    assert!((midi_to_hz(69.0) - 440.0).abs() < 1e-3);
    assert!((midi_to_hz(60.0) - 261.626).abs() < 1e-2);
    assert!((transpose(440.0, 12.0) - 880.0).abs() < 1e-3);
}

#[test]
fn recipes_shape_pitch_and_length() {
    let s = Sfx {
        wave: Wave::Sine,
        freq: 500.0,
        hold: 0.3,
        release: 0.0,
        ..Default::default()
    };
    let snd = s.render(RATE, 0);
    assert_eq!(snd.frames(), 14_400);
    assert!((dominant(snd.samples(), RATE, 200.0, 1000.0, 1.0) - 500.0).abs() <= 1.0);
    // a slide of +1 octave/s: the last 50 ms are near 500 × 2^0.275
    let up = Sfx {
        slide: 1.0,
        ..s.clone()
    }
    .render(RATE, 0);
    let end = &up.samples()[12_000..14_400];
    let f = dominant(end, RATE, 400.0, 900.0, 1.0);
    assert!((f - 500.0 * 2f32.powf(0.275)).abs() < 8.0, "{f}");
    // an arpeggio jumps by its semitones at its time
    let arp = Sfx {
        arp: 12.0,
        arp_at: 0.15,
        ..s.clone()
    }
    .render(RATE, 0);
    assert!(
        (dominant(&arp.samples()[9_000..14_000], RATE, 300.0, 1200.0, 2.0) - 1000.0).abs() <= 2.0
    );
    // the envelope: attack ramps, release falls to silence
    let env = Sfx {
        attack: 0.05,
        hold: 0.05,
        release: 0.1,
        ..s.clone()
    }
    .render(RATE, 0);
    assert!(rms(&env.samples()[0..600]) < rms(&env.samples()[2400..4800]));
    assert!(peak(&env.samples()[env.frames() - 50..]) < 0.01);
    // a low-pass makes it darker
    let saw = Sfx {
        wave: Wave::Saw,
        freq: 220.0,
        ..s.clone()
    };
    let dark = Sfx {
        filter: FilterKind::LowPass,
        cutoff: 400.0,
        ..saw.clone()
    };
    assert!(
        brightness(dark.render(RATE, 0).samples(), RATE, 2000.0)
            < brightness(saw.render(RATE, 0).samples(), RATE, 2000.0) * 0.5
    );
}

#[test]
fn seeds_vary_within_bounds_and_repeat_exactly() {
    for p in Preset::ALL {
        let a = p.sound(RATE, 1);
        assert_eq!(a, p.sound(RATE, 1), "{p:?}: same seed, same samples");
        if p.sfx().variation > 0.0 {
            let b = p.sound(RATE, 2);
            assert_ne!(a.samples(), b.samples(), "{p:?}: seeds differ");
            let ratio = a.duration() / b.duration();
            assert!((0.6..1.7).contains(&ratio), "{p:?}: {ratio}");
        }
    }
}

#[test]
fn every_preset_is_audible_unclipped_and_named() {
    for p in Preset::ALL {
        let s = p.sound(RATE, 3);
        assert_eq!(s.name(), p.name());
        assert!(
            s.duration() > 0.02 && s.duration() < 3.0,
            "{p:?}: {}",
            s.duration()
        );
        assert!(peak(s.samples()) <= 1.0, "{p:?} clips");
        assert!(
            rms(s.samples()) > 0.02,
            "{p:?} is too quiet: {}",
            rms(s.samples())
        );
        if !p.sfx().looping {
            let tail = &s.samples()[s.frames() - s.frames() / 50..];
            assert!(peak(tail) < 0.1, "{p:?} ends abruptly");
        }
    }
}

#[test]
fn looping_recipes_loop_without_a_click() {
    let hum = Preset::Hum.sound(RATE, 0);
    let lr = hum.loop_range();
    assert_eq!((lr.start, lr.end), (0, hum.frames()));
    let x = hum.samples();
    let seam = (x[0] - x[x.len() - 1]).abs();
    assert!(
        seam <= max_step(x) * 1.5 + 1e-4,
        "seam {seam} vs largest step {}",
        max_step(x)
    );
}

#[test]
fn the_text_form_round_trips_and_reports_errors() {
    for p in Preset::ALL {
        let s = p.sfx();
        let text = s.to_string();
        assert_eq!(Sfx::parse(&text).unwrap(), s, "{p:?}: {text}");
    }
    let s = Sfx::parse("# a comment\nwave=saw freq=110   # trailing\n  slide=-2 looping=yes\n")
        .unwrap();
    assert_eq!(
        (s.wave, s.freq, s.slide, s.looping),
        (Wave::Saw, 110.0, -2.0, true)
    );
    let e = Sfx::parse("wave=saw\nfreq=110 sldie=3").unwrap_err();
    assert_eq!((e.line, e.col), (2, 10));
    assert!(e.msg.contains("sldie"), "{e}");
    let e = Sfx::parse("freq=fast").unwrap_err();
    assert_eq!((e.line, e.col), (1, 1));
    assert!(Sfx::parse("wave=kazoo").is_err());
    assert!(Sfx::parse("freq").is_err());
    assert!(Sfx::parse("freq=inf").is_err());
    assert!(Sfx::parse("crush=300").is_err());
}

fn any_sfx() -> impl Strategy<Value = Sfx> {
    (
        (
            0usize..6,
            0.01f32..0.99,
            20.0f32..8000.0,
            -8.0f32..8.0,
            0.0f32..3.0,
        ),
        (
            0.0f32..0.1,
            0.0f32..0.3,
            0.0f32..0.3,
            0.0f32..1.0,
            0usize..4,
        ),
        (
            50.0f32..10_000.0,
            0.3f32..4.0,
            -4.0f32..4.0,
            0.0f32..300.0,
            0u8..12,
            1u8..6,
        ),
        (0.05f32..1.0, 0.0f32..1.0, any::<bool>()),
    )
        .prop_map(
            |(
                (w, duty, freq, slide, vib),
                (attack, hold, release, punch, fk),
                (cutoff, res, sweep, ring, crush, ds),
                (volume, variation, looping),
            )| Sfx {
                wave: Wave::ALL[w],
                duty,
                freq,
                slide,
                vibrato: vib,
                attack,
                hold,
                release,
                punch,
                filter: [
                    FilterKind::Off,
                    FilterKind::LowPass,
                    FilterKind::HighPass,
                    FilterKind::BandPass,
                ][fk],
                cutoff,
                resonance: res,
                sweep,
                ring,
                crush,
                downsample: ds,
                volume,
                variation,
                looping,
                ..Default::default()
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn any_recipe_renders_finite_bounded_and_parses_back(s in any_sfx(), seed in any::<u64>()) {
        let snd = s.render(22_050, seed);
        prop_assert!(snd.samples().iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        prop_assert_eq!(Sfx::parse(&s.to_string()).unwrap(), s);
    }
}
