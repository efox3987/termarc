//! The audio thread never allocates or frees: a busy mix (64 voices starting, stopping and
//! finishing, spatial voices moving, a stream, music changing intensity and song, every
//! effect on) renders through the real-time path with zero allocator calls.
#![allow(missing_docs)]

// (a test binary of its own, so the counting allocator sees only this test)

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use termarc_audio::realtime::channel;
use termarc_audio::{
    Bus, Command, DuckSettings, Listener, Mixer, MusicCommand, Params, ReverbSettings, Song,
    SongRef, Sound, Spatial, Stream, Tween, VoiceId,
};
use termarc_core::Vec2;

struct Counting;
static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static FREES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: forwarding to the system allocator with the caller's layout
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if COUNTING.load(Ordering::Relaxed) {
            FREES.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: `p` came from `alloc` above with this layout
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: as above
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

const RATE: u32 = 48_000;
const SONG: &str = "tempo 140
meter 4 4
instrument lead saw attack=0.01 decay=0.1 sustain=0.6 release=0.1 cutoff=2000 volume=0.2
drum kick wave=sine freq=140 slide=-5 hold=0.01 release=0.15 volume=0.3
track lead lead
track kick kick layer=1
pattern a 16
  lead: C4 E4 G4 C5 | G4 E4 C4 - | D4 F4 A4 D5 | A4 F4 D4 -
  kick: x . . . | x . . . | x . x . | x . . .
order a
loop 0
";

fn tone(freq: f32, seconds: f32) -> Sound {
    Sound::from_fn(RATE, seconds, |t| {
        0.2 * (std::f32::consts::TAU * freq * t).sin()
    })
}

#[test]
fn the_audio_thread_never_touches_the_allocator() {
    // the counter itself works
    COUNTING.store(true, Ordering::Relaxed);
    drop(std::hint::black_box(vec![1u8; 64]));
    COUNTING.store(false, Ordering::Relaxed);
    assert!(ALLOCS.load(Ordering::Relaxed) >= 1 && FREES.load(Ordering::Relaxed) >= 1);
    let song = SongRef(Arc::new(Song::parse(SONG).unwrap().compile(RATE)));
    let song2 = SongRef(Arc::new(
        Song::parse(&SONG.replace("tempo 140", "tempo 100"))
            .unwrap()
            .compile(RATE),
    ));
    let short: Vec<Sound> = (0..8)
        .map(|i| tone(200.0 + 50.0 * i as f32, 0.02 + 0.01 * i as f32))
        .collect();
    let long = tone(330.0, 2.0);
    let (stream, mut feeder) = Stream::manual(RATE, 8192);
    let chunk = vec![0.1f32; 1024];

    let (mut tx, mut rx) = channel(Mixer::new(RATE, 64), 4096);
    let setup = [
        Command::Limiter(Some(0.98)),
        Command::Reverb(ReverbSettings::default()),
        Command::BusReverb {
            bus: Bus::Sfx,
            send: 0.3,
        },
        Command::BusDelay {
            bus: Bus::Sfx,
            time: 0.2,
            feedback: 0.4,
            mix: 0.3,
        },
        Command::BusFilter {
            bus: Bus::Music,
            cutoff: 3000.0,
            seconds: 1.0,
        },
        Command::Ducking(DuckSettings {
            amount: 0.5,
            ..Default::default()
        }),
        Command::Listener(Listener::new(Vec2::new(0.0, 0.0), 0.0)),
        Command::Music(MusicCommand::Play {
            song: song.clone(),
            fade: 0.5,
            at_bar: false,
        }),
        Command::PlayStream {
            id: VoiceId(9_999),
            stream: stream.clone(),
            params: Params {
                bus: Bus::Ambience,
                looped: false,
                ..Default::default()
            },
        },
    ];
    for c in setup {
        tx.send(c).ok().unwrap();
    }
    let mut out = vec![0.0f32; 512];
    // warm up: let every effect and lazily-sized path run once
    for _ in 0..20 {
        feeder.push(&chunk);
        rx.render(&mut out);
    }
    let mut next_id = 1u64;
    let mut worst = (0, 0);
    for block in 0..600 {
        // game side (not counted): queue this block's commands, keep the stream fed
        for k in 0..3 {
            let s = &short[(block + k) % short.len()];
            let spatial = (k == 0)
                .then(|| Spatial::at(Vec2::new((block % 20) as f32 - 10.0, 3.0)).occluded(0.5));
            let _ = tx.send(Command::Play {
                id: VoiceId(next_id),
                sound: s.clone(),
                params: Params {
                    pan: 0.3,
                    pitch: 1.1,
                    reverb: 0.2,
                    spatial,
                    ..Default::default()
                },
            });
            next_id += 1;
        }
        if block % 10 == 0 {
            let _ = tx.send(Command::Play {
                id: VoiceId(next_id),
                sound: long.clone(),
                params: Params {
                    looped: true,
                    priority: 200,
                    ..Default::default()
                },
            });
            next_id += 1;
        }
        if block % 7 == 0 {
            let _ = tx.send(Command::Position {
                id: VoiceId(next_id - 3),
                pos: Vec2::new(2.0, -4.0),
            });
            let _ = tx.send(Command::Set {
                id: VoiceId(next_id - 1),
                tween: Tween::volume(0.3, 0.1),
            });
            let _ = tx.send(Command::Stop {
                id: VoiceId(next_id - 5),
                fade: 0.02,
            });
        }
        if block % 50 == 0 {
            let _ = tx.send(Command::Music(MusicCommand::Intensity(
                (block / 50 % 4) as u8,
            )));
        }
        if block == 300 {
            let _ = tx.send(Command::Music(MusicCommand::Play {
                song: song2.clone(),
                fade: 1.0,
                at_bar: true,
            }));
        }
        feeder.push(&chunk);
        // audio side (counted)
        ALLOCS.store(0, Ordering::Relaxed);
        FREES.store(0, Ordering::Relaxed);
        COUNTING.store(true, Ordering::Relaxed);
        rx.render(&mut out);
        COUNTING.store(false, Ordering::Relaxed);
        let (a, f) = (
            ALLOCS.load(Ordering::Relaxed),
            FREES.load(Ordering::Relaxed),
        );
        if a + f > worst.0 + worst.1 {
            worst = (a, f);
        }
        assert_eq!(
            (a, f),
            (0, 0),
            "block {block}: {a} allocations, {f} frees on the audio thread"
        );
        // game side again: take back what finished
        tx.collect();
    }
    assert!(
        rx.mixer().active_voices() > 10,
        "the mix really was busy: {}",
        rx.mixer().active_voices()
    );
    assert_eq!(worst, (0, 0));
}
