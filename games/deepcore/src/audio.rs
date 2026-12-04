//! Deepcore's sound: every effect synthesized from recipes (no audio files), positioned in
//! the world and muffled by walls, plus generated music whose intensity follows the fight.
//!
//! Sound is output only. The game pushes [`Noise`]s for things that happen in an instant (a
//! shot, a blast); everything else is observed by comparing this frame with the last
//! (creatures waking, flinching and dying, doors moving, pickups, footsteps). Nothing here
//! changes game state, so recordings and checksums are the same with or without sound.

use std::collections::HashMap;

use termarc::audio::{
    Audio, Bus, DuckSettings, Listener, Params, Preset, ReverbSettings, Sfx, Song, Sound, Spatial,
    Tween, VoiceId,
};
use termarc::prelude::*;
use termarc::render::raycast::WorldData;

use crate::combat::Weapon;
use crate::enemies::{Enemies, Kind, Mode};
use crate::items::Pickups;
use crate::level::Thing;
use crate::player::Player;
use crate::world::{Deck, Doors};
use crate::{Act, GameState};

/// Something audible that happened during a game step (pushed by the game; drained by the
/// sound system each frame).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Noise {
    /// The player fired.
    Fire(Weapon),
    /// The trigger clicked on an empty weapon.
    Empty,
    /// A creature spat acid from here.
    Spit(Vec2),
    /// A charge went off here.
    Blast(Vec2),
    /// Cracked rock gave way here.
    Shatter(Vec2),
    /// An arc bolt struck here.
    ArcHit(Vec2),
    /// Acid splashed on a wall here.
    Splat(Vec2),
    /// The Warden called its brood from here.
    Summon(Vec2),
}

/// Noises waiting for the sound system (a resource; not part of the game state).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Noises(pub Vec<Noise>);

/// Record a noise, if anything is listening.
pub fn emit(w: &World, n: Noise) {
    if let Some(mut q) = w.get_resource_mut::<Noises>() {
        q.0.push(n);
    }
}

/// The recipes, by name. Variations per name are rendered with different seeds.
const RECIPES: &[(&str, &str)] = &[
    (
        "pistol",
        "wave=square freq=900 slide=-9 hold=0.02 release=0.09 punch=0.8 filter=lowpass cutoff=4000 sweep=-4 volume=0.45 variation=0.3",
    ),
    (
        "scattergun",
        "wave=noise freq=3000 slide=-3 hold=0.04 release=0.28 punch=0.9 filter=lowpass cutoff=3200 sweep=-3 volume=0.6 variation=0.3",
    ),
    (
        "arc",
        "wave=saw freq=1800 slide=-4 vibrato=2 vibrato_rate=40 hold=0.06 release=0.15 ring=90 filter=bandpass cutoff=2500 resonance=2 volume=0.45 variation=0.4",
    ),
    (
        "launcher",
        "wave=sine freq=180 slide=-3 hold=0.03 release=0.2 punch=0.6 volume=0.6 variation=0.2",
    ),
    (
        "empty",
        "wave=square freq=2400 hold=0.005 release=0.02 volume=0.2",
    ),
    (
        "blast",
        "wave=noise freq=700 slide=-1.2 hold=0.2 release=1.1 punch=0.9 filter=lowpass cutoff=2600 sweep=-1.8 resonance=0.9 volume=0.65 variation=0.4",
    ),
    (
        "shatter",
        "wave=noise freq=1500 slide=-2 hold=0.08 release=0.5 punch=0.7 filter=lowpass cutoff=2500 sweep=-2 crush=6 volume=0.55 variation=0.4",
    ),
    (
        "arc-hit",
        "wave=noise freq=9000 hold=0.06 release=0.1 filter=bandpass cutoff=3500 resonance=3 sweep=-1.5 ring=120 crush=5 volume=0.4 variation=0.5",
    ),
    (
        "splat",
        "wave=noise freq=1200 slide=-2 hold=0.03 release=0.15 filter=bandpass cutoff=900 resonance=1.5 volume=0.45 variation=0.5",
    ),
    (
        "spit",
        "wave=pink freq=600 slide=1 hold=0.05 release=0.1 filter=bandpass cutoff=700 resonance=2 volume=0.5 variation=0.4",
    ),
    (
        "hurt",
        "wave=saw freq=220 slide=-2 hold=0.05 release=0.15 filter=lowpass cutoff=1200 volume=0.45 variation=0.3",
    ),
    (
        "footstep",
        "wave=pink freq=6000 hold=0.015 release=0.07 punch=0.5 filter=bandpass cutoff=380 resonance=1.2 volume=0.5 variation=0.6",
    ),
    (
        "door",
        "wave=saw freq=48 vibrato=0.3 vibrato_rate=9 hold=1 filter=lowpass cutoff=500 ring=17 volume=0.35 looping=true",
    ),
    (
        "door-thunk",
        "wave=saw freq=70 slide=-0.8 hold=0.08 release=0.25 punch=0.7 filter=lowpass cutoff=600 ring=31 volume=0.5 variation=0.2",
    ),
    (
        "pickup",
        "wave=square duty=0.25 freq=988 arp=5 arp_at=0.06 hold=0.1 release=0.15 volume=0.3",
    ),
    (
        "health",
        "wave=triangle freq=440 slide=1.2 hold=0.18 release=0.15 volume=0.4",
    ),
    (
        "weapon",
        "wave=square duty=0.3 freq=330 arp=12 arp_at=0.08 hold=0.22 release=0.2 volume=0.3",
    ),
    (
        "key",
        "wave=triangle freq=660 arp=7 arp_at=0.08 hold=0.18 release=0.25 vibrato=0.2 vibrato_rate=10 volume=0.4",
    ),
    (
        "crawler",
        "wave=noise freq=4000 hold=0.12 release=0.08 filter=bandpass cutoff=3000 resonance=4 ring=60 volume=0.35 variation=0.5",
    ),
    (
        "spitter",
        "wave=saw freq=300 vibrato=3 vibrato_rate=12 hold=0.2 release=0.15 filter=bandpass cutoff=800 resonance=2 volume=0.4 variation=0.4",
    ),
    (
        "brute",
        "wave=saw freq=80 slide=0.5 vibrato=1 vibrato_rate=6 hold=0.4 release=0.4 filter=lowpass cutoff=900 ring=40 volume=0.6 variation=0.3",
    ),
    (
        "warden",
        "wave=square freq=55 vibrato=2 vibrato_rate=3 hold=0.8 release=0.8 filter=lowpass cutoff=700 ring=23 resonance=1.5 volume=0.6 variation=0.2",
    ),
    (
        "death",
        "wave=noise freq=800 slide=-3 hold=0.1 release=0.4 filter=lowpass cutoff=1500 sweep=-3 volume=0.5 variation=0.4",
    ),
    (
        "blip",
        "wave=square freq=1200 hold=0.02 release=0.04 volume=0.3",
    ),
    (
        "clear",
        "wave=square duty=0.25 freq=523 arp=7 arp_at=0.12 hold=0.3 release=0.4 volume=0.3",
    ),
    (
        "dead",
        "wave=saw freq=220 slide=-1.2 hold=0.6 release=0.8 filter=lowpass cutoff=1200 sweep=-1 volume=0.45",
    ),
    (
        "victory",
        "wave=triangle freq=392 arp=12 arp_at=0.25 vibrato=0.3 vibrato_rate=6 hold=0.6 release=0.8 volume=0.45",
    ),
];

/// Variations rendered per sound.
const VARIATIONS: u64 = 4;

/// Every sound, rendered at the mixer's rate.
pub struct SoundBank {
    sounds: HashMap<&'static str, Vec<Sound>>,
    rate: u32,
}

impl SoundBank {
    /// Render the bank at `rate`.
    pub fn new(rate: u32) -> SoundBank {
        let mut sounds = HashMap::new();
        for &(name, text) in RECIPES {
            let sfx = Sfx::parse(text).unwrap_or_else(|e| panic!("recipe {name}: {e}"));
            let n = if sfx.variation > 0.0 { VARIATIONS } else { 1 };
            sounds.insert(
                name,
                (0..n).map(|s| sfx.render(rate, s).named(name)).collect(),
            );
        }
        sounds.insert("hum", vec![Preset::Hum.sound(rate, 0).named("hum")]);
        SoundBank { sounds, rate }
    }

    /// The sound `name`, variation picked by `pick`.
    pub fn get(&self, name: &str, pick: u64) -> &Sound {
        let v = &self.sounds[name];
        &v[(pick % v.len() as u64) as usize]
    }

    /// Every name.
    pub fn names(&self) -> impl Iterator<Item = &&'static str> {
        self.sounds.keys()
    }

    /// The rate it was rendered at.
    pub fn rate(&self) -> u32 {
        self.rate
    }
}

/// The songs.
pub fn songs() -> [(&'static str, Song); 3] {
    let parse = |name, text: &str| {
        (
            name,
            Song::parse(text).unwrap_or_else(|e| panic!("{name}.song: {e}")),
        )
    };
    [
        parse("station", include_str!("../music/station.song")),
        parse("depths", include_str!("../music/depths.song")),
        parse("core", include_str!("../music/core.song")),
    ]
}

/// Which song a deck plays.
pub fn song_for(deck: usize) -> &'static str {
    match deck {
        0..=3 => "station",
        4 | 5 => "depths",
        _ => "core",
    }
}

/// How muffled a sound at `to` is from `from`, heard at ear height `ear`: each cell in
/// between that is solid at that height (walls, closed doors, a raised floor or a low
/// ceiling) muffles it more; two or more is fully occluded.
pub fn occlusion(d: &WorldData, from: Vec2, to: Vec2, ear: f32) -> f32 {
    let cells = termarc::render::raycast::traverse(from, to);
    let (a, b) = (from.floor_point(), to.floor_point());
    let walls = cells
        .iter()
        .filter(|&&c| c != a && c != b)
        .filter(|c| match d.get(c.x, c.y) {
            None => true,
            Some(cell) => cell.is_solid() || cell.floor > ear || cell.top() < ear,
        })
        .count();
    (walls as f32 * 0.55).min(1.0)
}

/// Whether sound is on and how loud (a resource set from the command line).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundSettings {
    /// Master volume, 0..1.
    pub volume: f32,
    /// Music on.
    pub music: bool,
}

impl Default for SoundSettings {
    fn default() -> SoundSettings {
        SoundSettings {
            volume: 0.8,
            music: true,
        }
    }
}

/// What the sound system remembers between frames.
#[derive(Default)]
struct Memory {
    deck: usize,
    state: Option<GameState>,
    modes: Vec<(Kind, u8)>,
    taken: Vec<bool>,
    doors: Vec<f32>,
    door_voices: HashMap<usize, VoiceId>,
    health: i32,
    walked: f32,
    last_pos: Option<Vec2>,
    empty_cooldown: f32,
    picks: u64,
    song: Option<&'static str>,
    hum: Option<VoiceId>,
    difficulty: Option<crate::progress::Difficulty>,
}

fn mode_tag(m: Mode) -> u8 {
    match m {
        Mode::Idle => 0,
        Mode::Hunt => 1,
        Mode::Attack(_) => 2,
        Mode::Pain(_) => 3,
        Mode::Charge(..) => 4,
        Mode::Dead => 5,
    }
}

/// Distance a step takes (world units).
const STRIDE: f32 = 1.3;

/// Register the sound systems (they do nothing unless an `Audio` resource is present).
pub fn install(app: App) -> App {
    app.with_resource(Noises::default())
        .with_resource(SoundSettings::default())
        .with_system(Stage::PostUpdate, sound)
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Crawler => "crawler",
        Kind::Spitter => "spitter",
        Kind::Brute => "brute",
        Kind::Warden => "warden",
    }
}

/// Pitch for a creature's voice per kind (small things squeak, big things rumble).
fn kind_pitch(k: Kind) -> f32 {
    match k {
        Kind::Crawler => 1.4,
        Kind::Spitter => 1.0,
        Kind::Brute => 0.6,
        Kind::Warden => 0.45,
    }
}

fn pickup_sound(t: Thing) -> &'static str {
    match t {
        Thing::Health | Thing::Armour => "health",
        Thing::Keycard(_) => "key",
        Thing::Scattergun | Thing::ArcCutter | Thing::Launcher => "weapon",
        _ => "pickup",
    }
}

/// The per-frame sound system.
fn sound(w: &mut World) {
    let noises = w
        .get_resource_mut::<Noises>()
        .map(|mut q| std::mem::take(&mut q.0))
        .unwrap_or_default();
    if w.get_resource::<Audio>().is_none() {
        return;
    }
    if w.get_resource::<SoundBank>().is_none() {
        let rate = w.resource::<Audio>().rate();
        w.insert_resource(SoundBank::new(rate));
        let settings = *w.resource::<SoundSettings>();
        let mut a = w.resource_mut::<Audio>();
        a.set_master(settings.volume);
        a.bus_reverb(Bus::Sfx, 0.12);
        a.set_ducking(DuckSettings {
            amount: 0.35,
            ..Default::default()
        });
        if !settings.music {
            a.bus_volume(Bus::Music, 0.0, 0.0);
        }
        drop(a);
        w.insert_resource(Memory::default());
        w.insert_resource(songs().into_iter().collect::<HashMap<&'static str, Song>>());
    }
    let dt = w.resource::<Time>().delta.as_secs_f32();
    let state = *w.resource::<State<GameState>>().get();
    let toggled_music = w.resource::<ActionState<Act>>().just_triggered(Act::Music);
    let bank = w.resource::<SoundBank>();
    let mut mem = w.resource_mut::<Memory>();
    let mut audio = w.resource_mut::<Audio>();
    let deck = w.resource::<Deck>();
    let player = *w.resource::<Player>();
    let listener = Listener::screen(player.pos, player.yaw);
    audio.set_listener(listener);
    let z = player.eye;
    mem.picks = mem.picks.wrapping_add(1);
    let pick = mem.picks;

    if toggled_music {
        let mut s = w.resource_mut::<SoundSettings>();
        s.music = !s.music;
        audio.bus_volume(Bus::Music, if s.music { 1.0 } else { 0.0 }, 0.3);
    }

    // state changes: stings, menus, the pause filter
    if mem.state != Some(state) {
        let from = mem.state;
        mem.state = Some(state);
        match state {
            GameState::Paused => {
                audio.bus_filter(Bus::Sfx, 500.0, 0.15);
                audio.bus_filter(Bus::Music, 700.0, 0.15);
            }
            _ if from == Some(GameState::Paused) => {
                audio.bus_filter(Bus::Sfx, 20_000.0, 0.15);
                audio.bus_filter(Bus::Music, 20_000.0, 0.15);
            }
            _ => {}
        }
        let sting = match state {
            GameState::Dead => Some("dead"),
            GameState::DeckClear => Some("clear"),
            GameState::Victory => Some("victory"),
            GameState::Playing if from == Some(GameState::Title) => Some("blip"),
            _ => None,
        };
        if let Some(s) = sting {
            audio.play_on(bank.get(s, pick), Bus::Ui);
        }
        if state != GameState::Playing && state != GameState::Paused {
            for (_, id) in mem.door_voices.drain() {
                audio.stop(id, 0.1);
            }
        }
    }
    if let Some(s) = w.get_resource::<crate::progress::Session>() {
        if mem.difficulty.is_some() && mem.difficulty != Some(s.difficulty) {
            audio.play_on(bank.get("blip", pick), Bus::Ui);
        }
        mem.difficulty = Some(s.difficulty);
    }

    // music: a song per deck (the station's at the title); intensity from the fight
    let songs = w.resource::<HashMap<&'static str, Song>>();
    let want = match state {
        GameState::Title => Some("station"),
        GameState::Playing | GameState::Paused | GameState::DeckClear => Some(song_for(deck.n)),
        GameState::Dead | GameState::Victory => None,
    };
    if want != mem.song {
        match want {
            Some(name) => audio.music_at_bar(&songs[name], 2.0),
            None => audio.stop_music(1.5),
        }
        mem.song = want;
    }

    // a new deck (or a fresh start): forget what was, quietly; set the room
    let fresh = mem.deck != deck.n || mem.modes.is_empty() && !w.resource::<Enemies>().0.is_empty();
    if fresh {
        mem.deck = deck.n;
        mem.last_pos = None;
        for (_, id) in mem.door_voices.drain() {
            audio.stop(id, 0.1);
        }
        audio.set_reverb(ReverbSettings {
            room: 0.55 + 0.07 * deck.n.min(6) as f32,
            damping: 0.45,
            level: 0.7,
        });
        if let Some(h) = mem.hum.take() {
            audio.stop(h, 1.0);
        }
        let hum = audio.play_with(
            bank.get("hum", 0),
            Params {
                bus: Bus::Ambience,
                looped: true,
                volume: 0.0,
                pitch: 0.8 + 0.08 * deck.n as f32,
                priority: 250,
                ..Default::default()
            },
        );
        audio.set(hum, Tween::volume(0.5, 2.0));
        mem.hum = Some(hum);
    }

    let playing = state == GameState::Playing;
    deck.world.read(|d| {
        let at = |pos: Vec2| {
            Spatial::at(pos)
                .range(1.5, 28.0)
                .occluded(occlusion(d, player.pos, pos, z))
        };
        let play_at = |audio: &mut Audio, name: &str, pos: Vec2, pitch: f32, k: u64| {
            audio.play_with(
                bank.get(name, k),
                Params {
                    spatial: Some(at(pos)),
                    pitch,
                    reverb: 0.25,
                    ..Default::default()
                },
            )
        };
        // things the game reported
        for (i, n) in noises.iter().enumerate() {
            let k = pick.wrapping_add(i as u64);
            match *n {
                Noise::Fire(weapon) => {
                    let name = match weapon {
                        Weapon::Pistol => "pistol",
                        Weapon::Scattergun => "scattergun",
                        Weapon::ArcCutter => "arc",
                        Weapon::Launcher => "launcher",
                    };
                    audio.play_with(
                        bank.get(name, k),
                        Params {
                            reverb: 0.2,
                            priority: 200,
                            ..Default::default()
                        },
                    );
                }
                Noise::Empty => {
                    if mem.empty_cooldown <= 0.0 {
                        audio.play(bank.get("empty", k));
                        mem.empty_cooldown = 0.3;
                    }
                }
                Noise::Spit(p) => {
                    play_at(&mut audio, "spit", p, 1.0, k);
                }
                Noise::Blast(p) => {
                    play_at(&mut audio, "blast", p, 1.0, k);
                }
                Noise::Shatter(p) => {
                    play_at(&mut audio, "shatter", p, 1.0, k);
                }
                Noise::ArcHit(p) => {
                    play_at(&mut audio, "arc-hit", p, 1.0, k);
                }
                Noise::Splat(p) => {
                    play_at(&mut audio, "splat", p, 1.0, k);
                }
                Noise::Summon(p) => {
                    play_at(&mut audio, "warden", p, 1.3, k);
                }
            }
        }
        mem.empty_cooldown = (mem.empty_cooldown - dt).max(0.0);
        if !playing {
            return;
        }

        // creatures: waking, winding up, flinching, charging, dying
        let es = w.resource::<Enemies>();
        let mut hunting_near = 0;
        let mut hunting = 0;
        let mut warden = false;
        for (i, e) in es.0.iter().enumerate() {
            let tag = mode_tag(e.mode);
            let before = mem.modes.get(i).filter(|(k, _)| *k == e.kind).map(|m| m.1);
            if let Some(prev) = before
                && prev != tag
                && !fresh
            {
                let name = kind_name(e.kind);
                let p = kind_pitch(e.kind);
                let k = pick.wrapping_add(i as u64 * 7);
                match tag {
                    1 if prev == 0 => {
                        play_at(&mut audio, name, e.pos, p, k);
                    }
                    2 | 4 => {
                        play_at(&mut audio, name, e.pos, p * 1.25, k);
                    }
                    3 => {
                        play_at(&mut audio, name, e.pos, p * 1.6, k);
                    }
                    5 => {
                        play_at(&mut audio, "death", e.pos, p, k);
                    }
                    _ => {}
                }
            }
            if e.alive() && e.mode != Mode::Idle {
                let dist = (e.pos - player.pos).length();
                if dist < 14.0 {
                    hunting += 1;
                }
                if dist < 7.0 {
                    hunting_near += 1;
                }
                warden |= e.kind == Kind::Warden;
            }
        }
        mem.modes.clear();
        mem.modes
            .extend(es.0.iter().map(|e| (e.kind, mode_tag(e.mode))));
        let level = if warden || hunting_near >= 3 {
            3
        } else if hunting_near >= 1 || hunting >= 3 {
            2
        } else if hunting > 0 {
            1
        } else {
            0
        };
        audio.set_intensity(level);

        // pickups taken
        let items = w.resource::<Pickups>();
        if mem.taken.len() == items.0.len() && !fresh {
            for (i, it) in items.0.iter().enumerate() {
                if it.taken && !mem.taken[i] {
                    audio.play(bank.get(pickup_sound(it.thing), pick));
                }
            }
        }
        mem.taken.clear();
        mem.taken.extend(items.0.iter().map(|i| i.taken));

        // doors: a motor while moving, a thunk when they stop
        let doors = w.resource::<Doors>();
        if mem.doors.len() == doors.0.len() && !fresh {
            for (i, door) in doors.0.iter().enumerate() {
                let pos = Vec2::new(door.cell.x as f32 + 0.5, door.cell.y as f32 + 0.5);
                let moving = (door.open - mem.doors[i]).abs() > 1e-4;
                match (moving, mem.door_voices.get(&i).copied()) {
                    (true, None) => {
                        let id = audio.play_with(
                            bank.get("door", 0),
                            Params {
                                looped: true,
                                spatial: Some(at(pos)),
                                ..Default::default()
                            },
                        );
                        mem.door_voices.insert(i, id);
                    }
                    (true, Some(id)) => {
                        audio.set_occlusion(id, occlusion(d, player.pos, pos, z), 0.1);
                    }
                    (false, Some(id)) => {
                        audio.stop(id, 0.05);
                        mem.door_voices.remove(&i);
                        play_at(&mut audio, "door-thunk", pos, 1.0, pick);
                    }
                    (false, None) => {}
                }
            }
        }
        mem.doors.clear();
        mem.doors.extend(doors.0.iter().map(|d| d.open));

        // the player: footsteps, getting hurt
        if let Some(last) = mem.last_pos {
            mem.walked += (player.pos - last).length();
            if mem.walked >= STRIDE {
                mem.walked = 0.0;
                audio.play_with(
                    bank.get("footstep", pick),
                    Params {
                        volume: 0.6,
                        ..Default::default()
                    },
                );
            }
        }
        mem.last_pos = Some(player.pos);
        if player.vitals.health < mem.health && !fresh {
            audio.play_with(
                bank.get("hurt", pick),
                Params {
                    priority: 220,
                    ..Default::default()
                },
            );
        }
        mem.health = player.vitals.health;
    });
}
