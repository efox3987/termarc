//! Delve's sound, synthesized: every action plays its sound once (it's turn-based), placed
//! left or right of the player, over an ambience that grows darker with depth.
//!
//! Game code records [`Noise`]s where things happen; the sound system plays them each
//! frame. Nothing here changes game state, so replays and checksums are unaffected.

use std::collections::HashMap;

use termarc::audio::{Audio, Bus, Listener, Params, Sfx, Sound, Spatial, Tween, VoiceId};
use termarc::prelude::*;

use crate::GameMeta;
use crate::state::GameState;

/// Something audible that happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noise {
    /// The player took a step.
    Step,
    /// A melee blow at a cell: by the player or not, and whether it did damage.
    Hit {
        /// Where the blow landed.
        at: Point,
        /// The player struck it.
        by_player: bool,
        /// It did damage (otherwise it glanced off armour).
        hurt: bool,
    },
    /// A monster died here.
    Death(Point),
    /// The player picked something up.
    Pickup,
    /// The player put on or took off equipment.
    Equip,
    /// A healing potion.
    Potion,
    /// A lightning scroll struck here.
    Lightning(Point),
    /// A fireball went off here.
    Fireball(Point),
    /// A confusion scroll.
    Confuse(Point),
    /// The player levelled up.
    LevelUp,
    /// Down the stairs.
    Stairs,
}

/// Noises waiting for the sound system (a resource; not game state).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Noises(pub Vec<Noise>);

/// Record a noise, if anything is listening.
pub fn emit(w: &World, n: Noise) {
    if let Some(mut q) = w.get_resource_mut::<Noises>() {
        q.0.push(n);
    }
}

const RECIPES: &[(&str, &str)] = &[
    (
        "step",
        "wave=pink freq=5000 hold=0.01 release=0.06 punch=0.4 filter=bandpass cutoff=420 resonance=1.2 volume=0.35 variation=0.6",
    ),
    (
        "hit",
        "wave=noise freq=2000 slide=-3 hold=0.02 release=0.12 punch=0.8 filter=lowpass cutoff=2500 sweep=-2 volume=0.5 variation=0.5",
    ),
    (
        "hurt",
        "wave=saw freq=200 slide=-2 hold=0.05 release=0.15 filter=lowpass cutoff=1200 volume=0.45 variation=0.3",
    ),
    (
        "clink",
        "wave=square freq=1800 ring=730 hold=0.01 release=0.12 filter=bandpass cutoff=2500 resonance=2 volume=0.3 variation=0.4",
    ),
    (
        "death",
        "wave=noise freq=700 slide=-2.5 hold=0.08 release=0.35 filter=lowpass cutoff=1400 sweep=-2.5 volume=0.45 variation=0.4",
    ),
    (
        "pickup",
        "wave=square duty=0.25 freq=880 arp=5 arp_at=0.06 hold=0.1 release=0.12 volume=0.28",
    ),
    (
        "equip",
        "wave=noise freq=6000 hold=0.03 release=0.08 filter=bandpass cutoff=3000 resonance=2 ring=410 volume=0.3",
    ),
    (
        "potion",
        "wave=sine freq=300 slide=2 vibrato=1 vibrato_rate=14 hold=0.25 release=0.15 volume=0.4",
    ),
    (
        "lightning",
        "wave=noise freq=9000 hold=0.1 release=0.3 punch=1 filter=bandpass cutoff=3000 resonance=1 ring=120 crush=5 volume=0.55 variation=0.4",
    ),
    (
        "fireball",
        "wave=noise freq=800 slide=-1 hold=0.2 release=0.8 punch=0.9 filter=lowpass cutoff=2200 sweep=-1.6 resonance=0.9 volume=0.6 variation=0.3",
    ),
    (
        "confuse",
        "wave=triangle freq=600 vibrato=3 vibrato_rate=7 slide=-0.5 hold=0.3 release=0.3 volume=0.35",
    ),
    (
        "level-up",
        "wave=square duty=0.25 freq=523 arp=12 arp_at=0.1 hold=0.3 release=0.3 vibrato=0.2 vibrato_rate=8 volume=0.3",
    ),
    (
        "stairs",
        "wave=triangle freq=392 slide=-1.5 hold=0.35 release=0.3 volume=0.35",
    ),
    (
        "start",
        "wave=square freq=1200 hold=0.02 release=0.04 volume=0.3",
    ),
    (
        "dead",
        "wave=saw freq=220 slide=-1.2 hold=0.6 release=0.8 filter=lowpass cutoff=1200 sweep=-1 volume=0.45",
    ),
    (
        "victory",
        "wave=triangle freq=392 arp=12 arp_at=0.25 vibrato=0.3 vibrato_rate=6 hold=0.6 release=0.8 volume=0.45",
    ),
    (
        "drone",
        "wave=saw freq=55 vibrato=0.2 vibrato_rate=0.3 hold=1 filter=lowpass cutoff=260 resonance=1.4 ring=0.7 volume=0.4 looping=true",
    ),
    (
        "drip",
        "wave=sine freq=1400 slide=6 hold=0.004 release=0.06 volume=0.25 variation=0.6",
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

/// The ambience for a depth: (drone pitch, drone volume). Lower and louder deeper down.
pub fn ambience(depth: i32) -> (f32, f32) {
    let d = depth.clamp(1, 10) as f32 - 1.0;
    (1.0 - 0.045 * d, 0.25 + 0.03 * d)
}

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
    depth: i32,
    drone: Option<VoiceId>,
    picks: u64,
}

/// Register the sound system (it does nothing unless an `Audio` resource is present).
pub fn install(app: App) -> App {
    app.with_resource(Noises::default())
        .with_resource(SoundSettings::default())
        .with_system(Stage::PostUpdate, sound)
}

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
        let volume = w.resource::<SoundSettings>().volume;
        let mut a = w.resource_mut::<Audio>();
        a.set_master(volume);
        a.bus_reverb(Bus::Sfx, 0.2);
        drop(a);
        w.insert_resource(Memory::default());
    }
    let state = *w.resource::<State<GameState>>().get();
    let bank = w.resource::<SoundBank>();
    let mut mem = w.resource_mut::<Memory>();
    let mut audio = w.resource_mut::<Audio>();
    mem.picks = mem.picks.wrapping_add(1);
    let k = mem.picks;

    let here = w
        .query::<&crate::components::Position>()
        .with::<crate::components::Player>()
        .iter()
        .next()
        .map(|p| p.0);
    let cell = |p: Point| Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5);
    if let Some(p) = here {
        // facing up the screen: right on screen is right in the ears
        audio.set_listener(Listener::screen(cell(p), -std::f32::consts::FRAC_PI_2));
    }
    let at = |p: Point| Spatial::at(cell(p)).range(2.0, 40.0);

    if mem.state != Some(state) {
        let from = mem.state;
        mem.state = Some(state);
        let sting = match state {
            GameState::Dead => Some("dead"),
            GameState::Victory => Some("victory"),
            GameState::Playing if from == Some(GameState::MainMenu) => Some("start"),
            _ => None,
        };
        if let Some(s) = sting {
            audio.play_on(bank.get(s, k), Bus::Ui);
        }
        if state == GameState::MainMenu
            && let Some(d) = mem.drone.take()
        {
            audio.stop(d, 1.0);
            mem.depth = 0;
        }
    }

    // the ambience follows the depth
    if let Some(meta) = w.get_resource::<GameMeta>()
        && state != GameState::MainMenu
        && meta.depth != mem.depth
    {
        mem.depth = meta.depth;
        let (pitch, volume) = ambience(meta.depth);
        let drone = match mem.drone {
            Some(id) => id,
            None => {
                let id = audio.play_with(
                    bank.get("drone", 0),
                    Params {
                        bus: Bus::Ambience,
                        looped: true,
                        volume: 0.0,
                        pitch,
                        priority: 250,
                        ..Default::default()
                    },
                );
                mem.drone = Some(id);
                id
            }
        };
        audio.set(drone, Tween::volume(volume, 2.0));
        audio.set(drone, Tween::pitch(pitch, 2.0));
    }

    for (i, n) in noises.iter().enumerate() {
        let k = k.wrapping_add(i as u64);
        let placed = |audio: &mut Audio, name: &str, p: Point, reverb: f32| {
            audio.play_with(
                bank.get(name, k),
                Params {
                    spatial: Some(at(p)),
                    reverb,
                    ..Default::default()
                },
            );
        };
        match *n {
            Noise::Step => {
                audio.play_with(
                    bank.get("step", k),
                    Params {
                        volume: 0.7,
                        ..Default::default()
                    },
                );
            }
            Noise::Hit {
                at: p,
                by_player,
                hurt,
            } => {
                let name = match (hurt, by_player) {
                    (false, _) => "clink",
                    (true, true) => "hit",
                    (true, false) => "hurt",
                };
                placed(&mut audio, name, p, 0.15);
            }
            Noise::Death(p) => placed(&mut audio, "death", p, 0.25),
            Noise::Pickup => {
                audio.play(bank.get("pickup", k));
            }
            Noise::Equip => {
                audio.play(bank.get("equip", k));
            }
            Noise::Potion => {
                audio.play(bank.get("potion", k));
            }
            Noise::Lightning(p) => placed(&mut audio, "lightning", p, 0.3),
            Noise::Fireball(p) => placed(&mut audio, "fireball", p, 0.4),
            Noise::Confuse(p) => placed(&mut audio, "confuse", p, 0.3),
            Noise::LevelUp => {
                audio.play_on(bank.get("level-up", k), Bus::Ui);
            }
            Noise::Stairs => {
                audio.play(bank.get("stairs", k));
            }
        }
    }
}
