//! Songs: parsing, sample-exact timing, bar-quantised changes, crossfades, layers.
#![allow(missing_docs)]

use std::sync::Arc;

use proptest::prelude::*;
use termarc_audio::analysis::{channel, dominant, onset, rms};
use termarc_audio::{
    Command, Instrument, Mixer, MusicCommand, Song, SongRef, at_frame, parse_note, render_offline,
};

const RATE: u32 = 48_000;

fn play(song: &Song, fade: f32, at_bar: bool) -> Command {
    Command::Music(MusicCommand::Play {
        song: SongRef(Arc::new(song.compile(RATE))),
        fade,
        at_bar,
    })
}

fn render(cmds: &[(u64, Command)], seconds: f32) -> Vec<f32> {
    render_offline(RATE, 16, cmds, at_frame(seconds, RATE) as usize)
}

const DEMO: &str = "
# a demo
tempo 112
meter 4 4
instrument bass saw attack=0.005 decay=0.2 sustain=0.5 release=0.1 cutoff=600 volume=0.5
instrument pad triangle attack=0.3 release=0.6 detune=7 volume=0.25
drum kick wave=sine freq=160 slide=-5 hold=0.02 release=0.18 punch=0.6 volume=0.9
track bass bass
track pad pad layer=1 pan=-0.3
track kick kick layer=2 volume=0.8
pattern verse 16
  bass: C2 - - . C2 . G1 - | C2:5 - - . Eb2 . G1 .
  kick: x . . . x . . . | x . . . x . x .
pattern bridge 8
  pad: C4 - - - Eb4 - - -
order verse verse bridge
loop 1
";

#[test]
fn songs_parse() {
    let s = Song::parse(DEMO).unwrap();
    assert_eq!((s.tempo, s.beats_per_bar, s.steps_per_beat), (112.0, 4, 4));
    assert_eq!(s.instruments.len(), 3);
    assert!(matches!(s.instruments[2].1, Instrument::Drum(_)));
    assert_eq!(
        s.tracks.iter().map(|t| t.layer).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(s.tracks[1].pan, -0.3);
    assert_eq!(s.order, vec![0, 0, 1]);
    assert_eq!(s.loop_to, Some(1));
    let bass: Vec<_> = s.patterns[0]
        .notes
        .iter()
        .filter(|n| n.track == 0)
        .collect();
    // C2 held 3 steps, C2 1, G1 2, C2 (velocity 5) 3, Eb2 1, G1 1
    assert_eq!(
        bass.iter()
            .map(|n| (n.step, n.len, n.key))
            .collect::<Vec<_>>(),
        vec![
            (0, 3, 36),
            (4, 1, 36),
            (6, 2, 31),
            (8, 3, 36),
            (12, 1, 39),
            (14, 1, 31)
        ]
    );
    assert!((bass[3].velocity - 5.0 / 9.0).abs() < 1e-6);
    let kicks = s.patterns[0].notes.iter().filter(|n| n.track == 2).count();
    assert_eq!(kicks, 5);
    assert_eq!(s.steps_per_bar(), 16);
}

#[test]
fn notes_parse() {
    assert_eq!(parse_note("C4"), Some(60));
    assert_eq!(parse_note("A4"), Some(69));
    assert_eq!(parse_note("F#2"), Some(42));
    assert_eq!(parse_note("Bb3"), Some(58));
    // a sharp in a pattern is a note, not a comment; a `#` word is a comment
    let s = Song::parse("instrument a sine\ntrack t a\npattern p 4\n  t: C#4 . F#2 . # the rest is a comment C4\norder p #done\n").unwrap();
    assert_eq!(
        s.patterns[0]
            .notes
            .iter()
            .map(|n| n.key)
            .collect::<Vec<_>>(),
        vec![61, 42]
    );
    assert_eq!(parse_note("c-1"), Some(0));
    assert_eq!(parse_note("G9"), Some(127));
    for bad in ["H2", "C", "C#", "G#9", "x", "", "C4x"] {
        assert_eq!(parse_note(bad), None, "{bad}");
    }
}

#[test]
fn errors_point_at_the_problem() {
    let cases = [
        ("pattern p 4\n  nope: C4\norder p", (2, 3), "unknown track"),
        (
            "instrument a sine\ntrack t a\npattern p 4\n  t: C4 Q9\norder p",
            (4, 9),
            "not a note",
        ),
        (
            "instrument a sine\ntrack t a\npattern p 2\n  t: C4 . C4\norder p",
            (4, 11),
            "more than 2",
        ),
        (
            "instrument a sine\ntrack t a\npattern p 4\n  t: - C4\norder p",
            (4, 6),
            "holds nothing",
        ),
        ("track t nothing", (1, 9), "unknown instrument"),
        (
            "instrument a sine\ntrack t a\npattern p 4\n  t: C4:0\norder p",
            (4, 6),
            "velocity",
        ),
        ("tempo 120", (1, 1), "no `order`"),
        ("pattern p 4\norder p\nloop 3", (3, 6), "past the order"),
        ("drum k wave=sine freqq=3", (1, 18), "unknown key"),
        (
            "instrument a sine bogus=1",
            (1, 19),
            "unknown instrument setting",
        ),
        ("wobble 3", (1, 1), "unknown statement"),
        ("order p", (1, 7), "unknown pattern"),
    ];
    for (text, (line, col), what) in cases {
        let e = Song::parse(text).unwrap_err();
        assert_eq!((e.line, e.col), (line, col), "{text:?}: {e}");
        assert!(e.msg.contains(what), "{text:?}: {e}");
    }
}

/// One note at the start of every beat, at an awkward tempo (7422.68 frames a step). A
/// triangle starts at -1, so a note is audible on its very first sample (a band-limited
/// square's first sample is 0: PolyBLEP smooths its edge).
fn clicks(tempo: f32) -> Song {
    Song::parse(&format!(
        "tempo {tempo}\ninstrument sq triangle attack=0 decay=0 sustain=1 release=0.001 volume=0.5\ntrack t sq\npattern p 16\n  t: A4 . . . A4 . . . A4 . . . A4 . . .\norder p\nloop 0\n"
    ))
    .unwrap()
}

#[test]
fn notes_start_on_exact_samples_and_never_drift() {
    let song = clicks(97.0);
    let compiled = song.compile(RATE);
    let out = render(&[(0, play(&song, 0.0, false))], 20.0);
    let l = channel(&out, 0);
    // 20 s holds ~32 beats; check each beat's onset is exactly round(k × 4 × frames/step)
    let mut k = 0u64;
    loop {
        let at = compiled.step_frame(k * 4) as usize;
        if at + 10 >= l.len() {
            break;
        }
        assert!(l[at] != 0.0, "beat {k}: silent at its frame {at}");
        if at > 0 {
            assert_eq!(l[at - 1], 0.0, "beat {k}: sound before frame {at}");
        }
        k += 1;
    }
    assert!(k >= 30);
    assert!((compiled.frames_per_step - 48_000.0 * 60.0 / (97.0 * 4.0)).abs() < 1e-9);
}

#[test]
fn notes_have_their_pitch() {
    let song = clicks(120.0);
    let out = render(&[(0, play(&song, 0.0, false))], 2.0);
    let l = channel(&out, 0);
    let f = dominant(&l[100..5_900], RATE, 300.0, 600.0, 1.0);
    assert!((f - 440.0).abs() <= 1.5, "{f}");
}

#[test]
fn drums_are_pitched_from_middle_c() {
    let make = |note: &str| {
        Song::parse(&format!(
            "drum d wave=sine freq=500 hold=0.2 release=0\ntrack t d\npattern p 4\n  t: {note} . . .\norder p\n"
        ))
        .unwrap()
    };
    let at_c = channel(&render(&[(0, play(&make("C4"), 0.0, false))], 0.25), 0);
    let octave_up = channel(&render(&[(0, play(&make("C5"), 0.0, false))], 0.25), 0);
    assert!((dominant(&at_c[500..4_000], RATE, 200.0, 1500.0, 2.0) - 500.0).abs() <= 2.0);
    assert!((dominant(&octave_up[500..4_000], RATE, 200.0, 1500.0, 2.0) - 1000.0).abs() <= 2.0);
}

fn silent(name: &str) -> Song {
    Song::parse(&format!(
        "instrument a sine\ntrack {name} a\npattern p 16\norder p\nloop 0\n"
    ))
    .unwrap()
}

#[test]
fn a_change_at_the_bar_waits_for_the_bar_line() {
    let quiet = silent("q");
    let loud = clicks(120.0); // first note at its first step
    let fps = 48_000.0 * 60.0 / (120.0 * 4.0); // 6000 frames a step, 96000 a bar
    let out = render(
        &[
            (0, play(&quiet, 0.0, false)),
            (30_000, play(&loud, 0.0, true)),
        ],
        3.0,
    );
    let first = onset(&channel(&out, 0), 0.0).unwrap();
    assert_eq!(
        first,
        (16.0 * fps) as usize,
        "the new song starts on the bar line"
    );
    // without at_bar it starts at once
    let out = render(
        &[
            (0, play(&quiet, 0.0, false)),
            (30_000, play(&loud, 0.0, false)),
        ],
        1.0,
    );
    assert_eq!(onset(&channel(&out, 0), 0.0).unwrap(), 30_000);
}

fn pad(note: &str) -> Song {
    Song::parse(&format!(
        "instrument p sine attack=0.01 sustain=1 release=0.05 volume=0.5\ntrack t p\npattern a 16\n  t: {note} - - - - - - - - - - - - - - -\norder a\nloop 0\n"
    ))
    .unwrap()
}

#[test]
fn crossfades_keep_the_loudness_steady() {
    let out = render(
        &[
            (0, play(&pad("A4"), 0.0, false)),
            (48_000, play(&pad("E5"), 1.0, false)),
        ],
        3.0,
    );
    let l = channel(&out, 0);
    let before = rms(&l[24_000..48_000]);
    // every 50 ms window through the 1 s crossfade stays within ±1.5 dB
    for w in 0..20 {
        let a = 48_000 + w * 2400;
        let level = rms(&l[a..a + 2400]);
        let db = 20.0 * (level / before).log10();
        assert!(db.abs() < 1.5, "window {w}: {db:.2} dB");
    }
    // after it, only the new song: 659 Hz
    assert!((dominant(&l[110_000..130_000], RATE, 300.0, 800.0, 1.0) - 659.0).abs() <= 2.0);
}

#[test]
fn layers_follow_the_intensity_on_bar_lines() {
    let song = Song::parse(
        "instrument a sine sustain=1\ntrack base a\ntrack more a layer=1\ntrack most a layer=2\npattern p 16\n  base: C3 - - - - - - - - - - - - - - -\n  more: E3 - - - - - - - - - - - - - - -\n  most: G3 - - - - - - - - - - - - - - -\norder p\nloop 0\n",
    )
    .unwrap();
    let mut m = Mixer::new(RATE, 8);
    m.apply(play(&song, 0.0, false));
    let mut buf = vec![0.0; 2 * 1000];
    m.render(&mut buf);
    assert_eq!(
        m.music_state().layers,
        [1.0, 0.0, 0.0, 0.0],
        "calm: only layer 0"
    );
    m.apply(Command::Music(MusicCommand::Intensity(2)));
    // mid-bar: nothing changes yet (a bar is 96000 frames at 120 bpm)
    let mut buf = vec![0.0; 2 * 90_000];
    m.render(&mut buf);
    assert_eq!(m.music_state().layers, [1.0, 0.0, 0.0, 0.0]);
    // past the bar line plus a beat (24000 frames): layers 1 and 2 are up
    let mut buf = vec![0.0; 2 * 31_000];
    m.render(&mut buf);
    assert_eq!(m.music_state().layers, [1.0, 1.0, 1.0, 0.0]);
    assert_eq!(m.music_state().intensity, 2);
    // and the louder mix is audible
    let calm = render(&[(0, play(&song, 0.0, false))], 1.0);
    let busy = render(
        &[
            (0, Command::Music(MusicCommand::Intensity(2))),
            (0, play(&song, 0.0, false)),
        ],
        1.0,
    );
    assert!(rms(&busy[10_000..]) > rms(&calm[10_000..]) * 1.5);
}

#[test]
fn stopping_fades_out_and_play_once_songs_end() {
    let out = render(
        &[
            (0, play(&pad("A4"), 0.0, false)),
            (
                48_000,
                Command::Music(MusicCommand::Stop {
                    fade: 0.5,
                    at_bar: false,
                }),
            ),
        ],
        2.0,
    );
    let l = channel(&out, 0);
    assert!(rms(&l[30_000..48_000]) > 0.1);
    assert!(rms(&l[60_000..72_000]) < rms(&l[30_000..48_000]));
    assert!(
        l[48_000 + 24_000 + 2400..].iter().all(|v| v.abs() < 1e-4),
        "silent after the fade and release"
    );
    // a song without `loop` plays once; its notes finish; then it's handed back
    let once = Song::parse(
        "instrument a square release=0.01\ntrack t a\npattern p 4\n  t: C4 . . .\norder p\n",
    )
    .unwrap();
    let mut m = Mixer::new(RATE, 4);
    m.apply(play(&once, 0.0, false));
    m.render(&mut vec![0.0; 2 * 48_000]);
    assert!(!m.music_state().playing);
    assert_eq!(m.music_state().voices, 0);
    assert!(m.take_retired().count() >= 1, "the song came back");
}

#[test]
fn songs_for_another_rate_are_refused() {
    let mut m = Mixer::new(RATE, 4);
    let song = pad("A4");
    m.apply(Command::Music(MusicCommand::Play {
        song: SongRef(Arc::new(song.compile(44_100))),
        fade: 0.0,
        at_bar: false,
    }));
    assert_eq!(m.music_refused(), 1);
    assert!(!m.music_state().playing);
}

#[test]
fn music_is_deterministic() {
    let song = Song::parse(DEMO).unwrap();
    let cmds = vec![
        (0, play(&song, 0.0, false)),
        (40_000, Command::Music(MusicCommand::Intensity(3))),
        (300_000, play(&pad("C5"), 2.0, true)),
    ];
    let a = render(&cmds, 10.0);
    let b = render(&cmds, 10.0);
    assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()));
    assert!(a.iter().all(|v| v.is_finite() && v.abs() < 2.0));
    assert!(rms(&a) > 0.02);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn any_text_parses_or_errors_without_panicking(lines in prop::collection::vec("[a-z:#|.=0-9 \\-CDEFGAB]{0,40}", 0..12)) {
        let text = lines.join("\n");
        let _ = Song::parse(&text);
        let _ = Song::parse(&format!("{DEMO}\n{text}"));
    }
}

#[test]
fn the_demo_song_parses_and_plays_at_every_intensity() {
    let song = Song::parse(include_str!("../examples/demo.song")).unwrap();
    for level in 0..=3u8 {
        let out = render(
            &[
                (0, Command::Music(MusicCommand::Intensity(level))),
                (0, play(&song, 0.0, false)),
            ],
            4.0,
        );
        // balanced by hand: no clipping at any intensity, even without a limiter
        let peak = termarc_audio::analysis::peak(&out);
        assert!(
            out.iter().all(|v| v.is_finite()) && peak < 1.0,
            "level {level}: peak {peak}"
        );
        assert!(rms(&out) > 0.03, "level {level}: {}", rms(&out));
    }
}
