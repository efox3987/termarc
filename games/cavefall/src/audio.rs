//! Cavefall's sound, synthesized: the engine's hum follows the throttle and speed, charges
//! thump out and boom, rubble knocks as it lands, and the music deepens with the cave.
//!
//! Everything is observed from the game state once per rendered frame (the ship, the
//! charges, collision events, the rescue counters); nothing here writes game state, so
//! replays and checksums are the same with or without sound.

use std::collections::HashMap;

use termarc::audio::{
    Audio, Bus, DuckSettings, Listener, Params, Preset, Sfx, Song, Sound, Spatial, Tween, VoiceId,
};
use termarc::prelude::*;

use crate::GameState;
use crate::charges::{BLAST_RADIUS, Charge};
use crate::level::Level;
use crate::rescue::Rescue;
use crate::ship::{Ship, tuning};

const RECIPES: &[(&str, &str)] = &[
    (
        "engine",
        "wave=noise freq=900 hold=1 filter=lowpass cutoff=700 resonance=1.3 ring=37 volume=0.5 looping=true",
    ),
    (
        "launch",
        "wave=square freq=260 slide=-4 hold=0.03 release=0.12 punch=0.6 filter=lowpass cutoff=1800 volume=0.4 variation=0.3",
    ),
    (
        "blast",
        "wave=noise freq=600 slide=-1.4 hold=0.15 release=0.9 punch=0.9 filter=lowpass cutoff=2200 sweep=-2 resonance=0.9 volume=0.65 variation=0.4",
    ),
    (
        "crash",
        "wave=noise freq=500 slide=-1 hold=0.3 release=1.4 punch=1 filter=lowpass cutoff=2600 sweep=-1.5 crush=5 volume=0.75 variation=0.2",
    ),
    (
        "rubble",
        "wave=pink freq=5000 hold=0.02 release=0.12 punch=0.6 filter=bandpass cutoff=500 resonance=1.4 volume=0.5 variation=0.7",
    ),
    (
        "board",
        "wave=square duty=0.25 freq=784 arp=5 arp_at=0.07 hold=0.12 release=0.15 volume=0.3",
    ),
    (
        "land",
        "wave=triangle freq=523 arp=7 arp_at=0.09 hold=0.2 release=0.3 volume=0.35",
    ),
    (
        "lost",
        "wave=saw freq=330 slide=-1.5 hold=0.2 release=0.3 filter=lowpass cutoff=1500 volume=0.35",
    ),
    (
        "low-fuel",
        "wave=square duty=0.5 freq=1100 hold=0.06 release=0.03 volume=0.22",
    ),
    (
        "clear",
        "wave=square duty=0.25 freq=523 arp=7 arp_at=0.12 hold=0.35 release=0.4 volume=0.3",
    ),
    (
        "game-over",
        "wave=saw freq=196 slide=-1.2 hold=0.7 release=0.8 filter=lowpass cutoff=1200 sweep=-1 volume=0.45",
    ),
    (
        "drip",
        "wave=sine freq=1500 slide=6 hold=0.004 release=0.06 volume=0.3 variation=0.6",
    ),
    (
        "blip",
        "wave=square freq=1200 hold=0.02 release=0.04 volume=0.3",
    ),
];

/// Every sound, rendered at the mixer's rate.
pub struct SoundBank(HashMap<&'static str, Vec<Sound>>);

impl SoundBank {
    /// Render the bank at `rate`.
    pub fn new(rate: u32) -> SoundBank {
        let mut m = HashMap::new();
        for &(name, text) in RECIPES {
            let sfx = Sfx::parse(text).unwrap_or_else(|e| panic!("recipe {name}: {e}"));
            let n = if sfx.variation > 0.0 { 4 } else { 1 };
            m.insert(
                name,
                (0..n).map(|s| sfx.render(rate, s).named(name)).collect(),
            );
        }
        m.insert("hum", vec![Preset::Hum.sound(rate, 0).named("hum")]);
        SoundBank(m)
    }

    /// The sound `name`, variation `k`.
    pub fn get(&self, name: &str, k: u64) -> &Sound {
        let v = &self.0[name];
        &v[(k % v.len() as u64) as usize]
    }

    /// Every name.
    pub fn names(&self) -> impl Iterator<Item = &&'static str> {
        self.0.keys()
    }
}

/// The cave song.
pub fn song() -> Song {
    Song::parse(include_str!("../music/caves.song")).expect("caves.song")
}

/// Engine voice targets for a throttle state and speed (dots/s): (volume, pitch). Louder
/// and higher with thrust; pitch rises a little with speed either way.
pub fn engine_level(thrusting: bool, speed: f32) -> (f32, f32) {
    let s = (speed / 80.0).clamp(0.0, 1.0);
    if thrusting {
        (0.55, 1.0 + 0.35 * s)
    } else {
        (0.0, 0.8 + 0.2 * s)
    }
}

/// Rubble knocks allowed per second, and per frame.
pub const RUBBLE_PER_SECOND: f32 = 8.0;
const RUBBLE_PER_FRAME: usize = 2;
/// Slowest impact that makes a sound (dots/s).
pub const RUBBLE_MIN_SPEED: f32 = 6.0;

/// Sound settings from the command line (a resource).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundSettings {
    /// Master volume, 0..1.
    pub volume: f32,
}

impl Default for SoundSettings {
    fn default() -> SoundSettings {
        SoundSettings { volume: 0.8 }
    }
}

#[derive(Default)]
struct Memory {
    state: Option<GameState>,
    engine: Option<VoiceId>,
    hum: Option<VoiceId>,
    ship: bool,
    music: bool,
    charges: HashMap<Entity, Vec2>,
    charges_left: Option<u32>,
    passengers: u32,
    landed: Option<usize>,
    rescue: Rescue,
    level: u32,
    hits: EventReader<CollisionEvent>,
    rubble_budget: f32,
    low_fuel: f32,
    drip: f32,
    rng: u64,
    picks: u64,
}

impl Memory {
    /// A tiny generator for ambience timing (never the game's own random numbers).
    fn rand(&mut self) -> f32 {
        self.rng = self
            .rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Register the sound system (it does nothing unless an `Audio` resource is present).
pub fn install(app: App) -> App {
    app.with_resource(SoundSettings::default())
        .with_system(Stage::PostUpdate, sound)
}

fn spatial(pos: Vec2) -> Spatial {
    Spatial::at(pos).range(12.0, 260.0)
}

fn sound(w: &mut World) {
    if w.get_resource::<Audio>().is_none() {
        return;
    }
    if w.get_resource::<SoundBank>().is_none() {
        let rate = w.resource::<Audio>().rate();
        w.insert_resource(SoundBank::new(rate));
        let volume = w.resource::<SoundSettings>().volume;
        let mut a = w.resource_mut::<Audio>();
        a.set_master(volume);
        a.bus_reverb(Bus::Sfx, 0.18);
        a.set_ducking(DuckSettings {
            amount: 0.3,
            ..Default::default()
        });
        drop(a);
        w.insert_resource(Memory {
            rng: 0x5eed,
            ..Default::default()
        });
        w.insert_resource(song());
    }
    let dt = w.resource::<Time>().delta.as_secs_f32();
    let state = *w.resource::<State<GameState>>().get();
    let bank = w.resource::<SoundBank>();
    let song = w.resource::<Song>();
    let mut mem = w.resource_mut::<Memory>();
    let mut audio = w.resource_mut::<Audio>();
    mem.picks = mem.picks.wrapping_add(1);
    let k = mem.picks;

    let ship = w
        .query::<(Entity, &RigidBody, &Ship)>()
        .iter()
        .next()
        .map(|(e, b, s)| (e, *b, *s));
    let level = w.resource::<Level>();
    let rescue = *w.resource::<Rescue>();
    let fresh_cave = mem.level != level.number;
    if fresh_cave {
        mem.level = level.number;
        mem.charges.clear();
        mem.charges_left = None;
        mem.landed = None;
        mem.passengers = 0;
        mem.rescue = rescue;
    }
    if let Some((_, b, _)) = ship {
        audio.set_listener(Listener::screen(b.pos, -std::f32::consts::FRAC_PI_2));
    }

    // screens: stings, music, the pause filter
    if mem.state != Some(state) {
        let from = mem.state;
        mem.state = Some(state);
        match state {
            GameState::Paused => audio.bus_filter(Bus::Sfx, 500.0, 0.15),
            _ if from == Some(GameState::Paused) => audio.bus_filter(Bus::Sfx, 20_000.0, 0.15),
            _ => {}
        }
        let sting = match state {
            GameState::LevelComplete => Some("clear"),
            GameState::GameOver => Some("game-over"),
            GameState::Playing if from == Some(GameState::Title) => Some("blip"),
            _ => None,
        };
        if let Some(s) = sting {
            audio.play_on(bank.get(s, k), Bus::Ui);
        }
        match state {
            GameState::GameOver => {
                audio.stop_music(2.0);
                mem.music = false;
            }
            GameState::LevelComplete => audio.set_intensity(0),
            _ if !mem.music => {
                audio.music_at_bar(&song, 1.5);
                mem.music = true;
            }
            _ => {}
        }
        if mem.hum.is_none() {
            let hum = audio.play_with(
                bank.get("hum", 0),
                Params {
                    bus: Bus::Ambience,
                    looped: true,
                    volume: 0.0,
                    pitch: 0.6,
                    priority: 250,
                    ..Default::default()
                },
            );
            audio.set(hum, Tween::volume(0.3, 3.0));
            mem.hum = Some(hum);
        }
    }

    let flying = state == GameState::Playing;
    // the engine: one looping voice following the throttle
    let engine = match mem.engine {
        Some(id) => id,
        None => {
            let id = audio.play_with(
                bank.get("engine", 0),
                Params {
                    looped: true,
                    volume: 0.0,
                    priority: 240,
                    ..Default::default()
                },
            );
            mem.engine = Some(id);
            id
        }
    };
    let (vol, pitch) = match ship {
        Some((_, b, s)) if flying => engine_level(s.thrusting, b.vel.length()),
        _ => (0.0, 0.8),
    };
    audio.set(engine, Tween::volume(vol, 0.06));
    audio.set(engine, Tween::pitch(pitch, 0.1));

    // the ship gone while crashed: it blew up
    if mem.ship && ship.is_none() && state == GameState::Crashed {
        audio.play_with(
            bank.get("crash", k),
            Params {
                priority: 230,
                reverb: 0.3,
                ..Default::default()
            },
        );
    }
    mem.ship = ship.is_some();

    // charges: launched (the count drops), and gone off (the entity disappears)
    if let Some((_, _, s)) = ship {
        if let Some(before) = mem.charges_left
            && s.charges < before
        {
            audio.play(bank.get("launch", k));
        }
        mem.charges_left = Some(s.charges);
    }
    let now: HashMap<Entity, Vec2> = w
        .query::<(Entity, &RigidBody, &Charge)>()
        .iter()
        .map(|(e, b, _)| (e, b.pos))
        .collect();
    for (e, pos) in mem.charges.iter() {
        if !now.contains_key(e) {
            // bigger blasts would scale the low end: pitch down with radius
            let size = BLAST_RADIUS / 5.0;
            audio.play_with(
                bank.get("blast", k.wrapping_add(e.index() as u64)),
                Params {
                    spatial: Some(spatial(*pos)),
                    pitch: 1.0 / size.sqrt(),
                    reverb: 0.35,
                    priority: 200,
                    ..Default::default()
                },
            );
        }
    }
    mem.charges = now;

    // rubble: the hardest landings this frame, within a budget
    mem.rubble_budget = (mem.rubble_budget + dt * RUBBLE_PER_SECOND).min(RUBBLE_PER_SECOND * 0.5);
    let ship_e = ship.map(|s| s.0);
    let mut knocks: Vec<CollisionEvent> = {
        let events = w.resource::<Events<CollisionEvent>>();
        mem.hits
            .read(&events)
            .filter(|h| Some(h.a) != ship_e && h.b != ship_e && h.speed >= RUBBLE_MIN_SPEED)
            .copied()
            .collect()
    };
    knocks.sort_by(|a, b| b.speed.total_cmp(&a.speed));
    for h in knocks.iter().take(RUBBLE_PER_FRAME) {
        if mem.rubble_budget < 1.0 {
            break;
        }
        mem.rubble_budget -= 1.0;
        let r = mem.rand();
        audio.play_with(
            bank.get("rubble", k.wrapping_add(h.a.index() as u64)),
            Params {
                spatial: Some(spatial(h.point)),
                volume: (h.speed / 40.0).clamp(0.2, 1.0),
                pitch: 0.8 + 0.4 * r,
                priority: 60,
                ..Default::default()
            },
        );
    }

    if !fresh_cave {
        // miners: boarding, lost
        if let Some((_, _, s)) = ship
            && s.passengers > mem.passengers
        {
            audio.play(bank.get("board", k));
        }
        if rescue.lost > mem.rescue.lost {
            audio.play_on(bank.get("lost", k), Bus::Ui);
        }
        // touching down on a pad
        let landed = ship.and_then(|s| s.2.landed_on);
        if landed.is_some() && landed != mem.landed && state != GameState::LevelComplete {
            audio.play(bank.get("land", k));
        }
    }
    mem.passengers = ship.map_or(0, |s| s.2.passengers);
    mem.landed = ship.and_then(|s| s.2.landed_on);
    mem.rescue = rescue;

    // low fuel: a beep every second under a fifth of a tank
    match ship {
        Some((_, _, s)) if flying && s.fuel < tuning::MAX_FUEL * 0.2 && s.fuel > 0.0 => {
            mem.low_fuel -= dt;
            if mem.low_fuel <= 0.0 {
                audio.play_on(bank.get("low-fuel", 0), Bus::Ui);
                mem.low_fuel = 1.0;
            }
        }
        _ => mem.low_fuel = 0.0,
    }

    // the music deepens with the ship's depth
    if flying && let Some((_, b, _)) = ship {
        let depth = (b.pos.y / crate::level::LEVEL_H as f32).clamp(0.0, 1.0);
        audio.set_intensity(((depth * 4.0) as u8).min(3));
    }

    // drips somewhere in the cave
    if flying && let Some((_, b, _)) = ship {
        mem.drip -= dt;
        if mem.drip <= 0.0 {
            let (rx, ry, rp) = (mem.rand(), mem.rand(), mem.rand());
            let at = b.pos + Vec2::new((rx - 0.5) * 160.0, (ry - 0.5) * 80.0);
            audio.play_with(
                bank.get("drip", k),
                Params {
                    bus: Bus::Ambience,
                    spatial: Some(spatial(at)),
                    pitch: 0.7 + 0.6 * rp,
                    reverb: 0.6,
                    priority: 20,
                    ..Default::default()
                },
            );
            mem.drip = 1.5 + 3.0 * mem.rand();
        }
    }
}
