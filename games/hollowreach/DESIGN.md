# Hollowreach: design

An original souls-like horde-survivor, built as termarc's stress test for 3D, crowds and action combat. All names, characters, items, numbers and writing here are our own. Assets are CC0 (see [ASSETS.md](ASSETS.md)).

## Premise and tone

Hollowreach was a cathedral-kingdom built into the walls of a vast sinkhole. It is now consumed by **the Bloom**, a rot that knits the dead into one hungry swarm. You are a **Pilgrim** descending the reach, with **15 minutes of torchlight** per run.

The look is grounded and weathered:
- materials: wet stone, tarnished steel, torn cloth
- atmosphere: volumetric fog and rain
- lighting: warm candles and torches against cold moonlight

The Bloom glows a sickly amber from inside the cracks. Nothing is cartoonish, except the bosses' mouths.

**Biomes**:
- **The Ashen Cloister** (minutes 0–7): a roofless abbey, a graveyard and a chapel, in rain and candlelight.
- **The Drowned Foundry** (minutes 7–15, after the first boss falls): flooded forges, rusted cranes and ember light.

**Overtime Surge** (15:00): the torch gutters, elites pour in endlessly, and the Bloom Heart wakes.

## Units and frame data

- **Units:** metres and seconds.
- **Timing:** the simulation runs at 60 Hz fixed steps. All frame numbers are at 60 Hz.
- **Time scale:** Stillpoint slows simulated time (`Time` scale), but frame windows are counted in *player* frames, which aren't slowed for the player.

## The Pilgrim

| Stat | Base |
|---|---|
| Max HP | 100 |
| Armour (flat reduction per hit) | 0 |
| Walk speed | 6.0 m/s |
| Acceleration / deceleration | 40 / 30 m/s² |
| Jump velocity | 6.5 m/s (apex about 1.08 m at g = 19.6 m/s²) |
| Air control | 35% of ground acceleration |
| Pickup radius | 2.0 m |
| Hurtbox | capsule r 0.35 m, h 1.8 m (0.9 m crouching or sliding) |
| Contact damage grace | 0.5 s after taking damage (separate from dodge invincibility) |

### Dodge roll

| | Value |
|---|---|
| Duration | 27 frames (0.45 s) |
| Invincibility | frames 4–15 inclusive (12 frames, 0.2 s) |
| Distance | 3.2 m (ease-out curve; frames 1–18 move, 19–27 recover) |
| Charges | 2; each recharges in 1.2 s, one at a time |
| Cancels | can cancel jump landing recovery and slide; cannot be cancelled except into a jump on frames 22–27 |
| Input buffer | 9 frames (a press slightly early still rolls) |
| Direction | input direction, or backwards if there is none (a backstep: 2.0 m, the same invincibility) |

**Stillpoint** (perfect dodge): a hit that would have landed during frames 4–15 instead triggers:
- time scale 0.3 for 0.4 s of real time
- one charge refunded (it can exceed the maximum for 3 s)
- the next damaging hit within 3 s is a guaranteed critical (×2)
- the chime, and a brief desaturation

A cooldown of 1.0 s between Stillpoints stops them being farmed against multi-hits.

### Crouch, slide and slide-jump

- **Crouch** (held, or toggled on terminals without key releases): walk at 45% speed with the low hurtbox.
- **Slide:**
  - Starts when crouch is pressed while moving at 70% or more of walk speed on the ground.
  - Entry speed is current speed × 1.10. Friction is 2.5 m/s² on flat ground; along the slope, gravity × sin(slope) accelerates or decelerates you.
  - Ends when speed drops below 3.0 m/s, or crouch is released (after a minimum of 10 frames).
  - Low hurtbox throughout; the slide can be steered at 20% of ground acceleration.
- **Slide-jump:** jumping during a slide keeps your horizontal velocity × 1.15. The jump is 90% of normal height.
- **Chained hops:**
  - If you land and jump again within 6 frames while still holding crouch, your horizontal speed is kept rather than clamped to walk speed.
  - The cap is `walk × (1 + 1.2 × (1 − 0.6^n))` for the n-th consecutive hop, tending to 2.2× walk speed.
  - Missing the window resets the chain; ground friction resumes.
- **Slopes:** steeper than 50° can't be walked; you slide down them.

## Run structure

| Time | Event |
|---|---|
| 0:00 | Cloister. Mites only. |
| 1:00 | + Leapers |
| 2:30 | + Husks |
| 3:00 | first elite |
| 4:00 | + Burrowers |
| 5:00 | + Spitters, chest wave |
| 6:00 | elite pair |
| 7:00 | **The Mother Mound** (the arena gates close; the horde pauses) |
| after the boss | descend to the Foundry; + Lanternbugs |
| 9:00 | + Shellbacks, elites every 90 s |
| 11:00 | + Weavers |
| 12:30 | elite trio, chest wave |
| 14:00 | **The Gilded Cantor** |
| 15:00 | **Overtime Surge**: elites only, +10% spawn rate per 30 s; the Bloom Heart can be engaged at the Foundry's heart |

**Spawn director.**
- The target population is `P(t) = 40 + 26·t + 4.2·t²` (t in minutes), capped at 3,000 live enemies.
- Enemies spawn in arcs 18–30 m from the player, outside the camera's view where possible, on walkable ground.
- Enemies more than 45 m away are recycled: they despawn and respawn ahead of the player.
- Overtime ignores the cap (up to 6,000) for the stress test.

### Experience

| | Value |
|---|---|
| XP to reach level L+1 | `5 + 7·L + 0.9·L²` (L = current level) |
| Soul values | small 1, medium 5, large 25 |
| Soul merging | souls within 0.5 m of each other merge when there are more than 400 on the ground |
| Elites | always drop a large soul and a 30% chance of a chest |
| Bosses | drop a chest of 5 and fully heal you |

## Characters

| Pilgrim | Look | Starting weapon | Trait | Stat changes |
|---|---|---|---|---|
| **Ilka, the Tether-Diver** | grave-diver in oilskins, a chain coiled over her shoulder | Hookline | Dodges recharge 25% faster; Stillpoints pull souls within 8 m | — |
| **Bram, the Lamp-Keeper** | stooped friar with a censer-lantern | Lantern Shards | +40% pickup radius; his lantern is a real shadow-casting light | −10 max HP |
| **Oda, the Quarry-Singer** | broad stonemason in a leather apron | Resonance Hammer | +30% area, +20 max HP | roll distance 2.6 m, slide friction −20% |
| **Nim, the Cartographer** | lean scout with a sextant | Ricochet Compass | +15% move speed; each chained hop gives +5% damage for 3 s (max 5 stacks) | −10 max HP |

Unlocks:
- Ilka is available from the start.
- Bram: defeat the Mother Mound.
- Oda: reach 10:00 with any Pilgrim.
- Nim: chain 10 slide-hops in one run.

## Weapons

General rules:
- **Slots:** 6 weapons. Each has levels 1–5.
- **Evolution:** at level 5, holding the paired item (any level) evolves the weapon at the next chest.
- **Damage:** listed values are at level 1, scaled by +20% per level unless a level row says otherwise. Area, projectile count, cooldown and duration are further modified by items.

| Weapon | Damage | Cooldown | Area / range | Behaviour | Per level |
|---|---|---|---|---|---|
| Hookline | 14 | 1.1 s | 3.0 m arc, 140° | sweeps in front (facing) | L2 +1 sweep behind · L3 +20% area · L4 −15% cooldown · L5 hits twice |
| Lantern Shards | 8 ×2 | 1.3 s | 12 m homing | homes in on the nearest enemies | L2 +1 shard · L3 +1 pierce · L4 +1 shard · L5 +30% speed |
| Resonance Hammer | 22 | 2.4 s | ring 4.5 m | slam; the ring expands over 0.4 s | L2 +area · L3 knockback · L4 second ring · L5 −20% cooldown |
| Ricochet Compass | 12 | 1.6 s | 3 bounces | the disc bounces to the nearest unhit enemy | L2 +2 bounces · L3 +speed · L4 +1 disc · L5 +2 bounces |
| Spore Censer | 4 per 0.25 s | trail | clouds 1.6 m for 2 s | dropped every 0.4 m you travel | L2 +duration · L3 +area · L4 slows 15% · L5 +damage |
| Frost Lattice | 10 | 2.0 s | a 6-spike line | slows 30% for 1.5 s | L2 +2 spikes · L3 +slow · L4 +1 line · L5 freezes 0.5 s |
| Wasp Drones | 6 | — | orbit 2.5 m | 2 drones dart at enemies within 6 m | L2 +1 drone · L3 +speed · L4 +1 drone · L5 +damage |
| Tinder Bolts | 18 | 1.0 s | 25 m, pierces 2 | fires where you face | L2 +1 bolt · L3 +pierce · L4 +1 bolt · L5 −20% cooldown |
| Gravemines | 30 | on dodge/slide start (max 1 per 0.3 s) | 2.2 m | arms in 0.3 s, lasts 8 s, up to 8 at once | L2 +area · L3 +2 max · L4 +damage · L5 chain detonation |
| Vortex Sigil | 5 per 0.2 s, then 35 burst | 4.0 s | pull 5 m | placed at the densest nearby cluster | L2 +radius · L3 +burst · L4 −cooldown · L5 two sigils |
| Thorn Mantle | 3 + armour per 0.3 s | aura | 2.2 m | always on | L2 +area · L3 +damage · L4 +armour scaling · L5 knockback |
| Arc Lattice | 16 | 1.8 s | 4 chains, 5 m | lightning chains between enemies | L2 +2 chains · L3 +damage · L4 +range · L5 stuns 0.3 s |

| Evolution | From + item | Effect |
|---|---|---|
| Gravewhirl | Hookline + Tether Coil | two chains orbit at 3 m constantly (24 dmg per hit, 0.25 s per enemy) |
| Daybreak Choir | Lantern Shards + Prism Lens | shards split into 3 on hit; +2 shards |
| Quakebell | Resonance Hammer + Bedrock Heart | 3 rings, each stuns 0.4 s |
| Starwheel | Ricochet Compass + Lodestone | the disc never returns; it bounces forever and pulls souls within 4 m |
| Ashbloom | Spore Censer + Ember Gland | clouds ignite (+burn 6/s) and spread to touching clouds |
| Glacier Spine | Frost Lattice + Cold Iron | freezes 1 s; frozen enemies shatter for 40 area damage |
| Swarm Engine | Wasp Drones + Hive Battery | +1 drone per 50 kills (max 12) |
| Railfire | Tinder Bolts + Flint Sight | every 3rd volley is a 40 m beam (60 dmg, infinite pierce) |
| Echo Mines | Gravemines + Stillwater Charm | a Stillpoint detonates every mine at 2× damage |
| Event Horizon | Vortex Sigil + Moon Core | pull 9 m, lasts 3 s, burst 90 |
| Briarheart | Thorn Mantle + Bark Plate | reflects 100% of contact damage taken |
| Stormweave | Arc Lattice + Copper Vein | chains fork (each hit spawns 2 chains, depth 3) |

## Items

6 slots; each level adds the listed amount again.

| Item | Per level | Max level |
|---|---|---|
| Tether Coil | +10% area | 5 |
| Prism Lens | +1 projectile (lv 1, 3, 5) | 5 |
| Bedrock Heart | +20 max HP | 5 |
| Lodestone | +25% pickup radius | 5 |
| Ember Gland | +15% damage over time | 5 |
| Cold Iron | +12% duration | 5 |
| Hive Battery | −6% cooldown on drones and orbitals, +8% attack speed | 5 |
| Flint Sight | +5% crit chance, +15% crit damage | 5 |
| Stillwater Charm | +2 invincibility frames, +15% Stillpoint slow time | 5 |
| Moon Core | +8% XP | 5 |
| Bark Plate | +1 armour | 5 |
| Copper Vein | +1 bounce or chain | 5 |
| Feather Greaves | +8% jump height, +6% air control | 5 |
| Skidplate | +10% slide speed and duration; slides deal 8 contact damage (+8/level) | 5 |
| Second Wind | +1 dodge charge | 1 |
| Hourglass Sand | −6% cooldown | 5 |
| Glass Fang | +12% damage, −8 max HP | 5 |
| Knucklebone | +10% luck (rarer cards and chests) | 5 |
| Regrowth Moss | +0.3 HP/s | 5 |
| Ferryman's Coin | revive once at 50% HP | 1 |

**Level-up cards.**
- Each level-up offers 3 choices, weighted by luck. A full inventory offers only upgrades.
- Each run starts with 2 rerolls, 1 banish and 1 skip. Chests and shrines grant more.

**Chests** hold 1 upgrade (75%), 3 (20%) or 5 (5%); luck shifts the odds.

**Shrines** appear 3 times per biome. Standing in one for 3 s grants a choice of one blessing (for example +10% damage) and one curse (for example +15% spawn rate and +20% XP). They can also be ignored.

## Enemies

All enemies are Bloom-reanimated dead: humanoid rigs with Bloom growths. Every attack has a wind-up pose, a telegraph (on the ground or a glint), and its own sound.

| Enemy | HP | Speed | Damage | Behaviour and telegraph | From |
|---|---|---|---|---|---|
| Mite | 8 | 7.0 | 5 contact | swarmer; flocks | 0:00 |
| Husk | 60 | 3.2 | 12 swing | armoured knight; 0.6 s overhead swing in a 1.6 m arc | 2:30 |
| Leaper | 20 | 5.0 | 14 pounce | crouches 0.5 s (a red line shows its path), then pounces 6 m | 1:00 |
| Spitter | 25 | 3.5 | 8 + pool 4/s | 0.7 s rear-back, then lobs bile; the pool lasts 3 s | 5:00 |
| Burrower | 30 | 4.0 underground | 16 eruption | emerges under you: the ring grows for 0.8 s, then it erupts | 4:00 |
| Lanternbug | 15 | 5.5 | 20 burst, 2.5 m | swells for 1.0 s when within 3 m, then bursts | Foundry |
| Shellback | 80 | 2.5, charging 11 | 18 charge | paws for 0.8 s, then charges straight 15 m; stunned 2 s if it hits a wall | 9:00 |
| Weaver | 35 | 3.0 | — | lays a 3 m web (slows 50%) every 4 s; slide-jumping clears webs | 11:00 |

**Scaling:** HP × (1 + 0.12 · minute). Damage × (1 + 0.05 · minute).

**Elites:** ×6 HP, ×1.25 size, glowing growths, and one affix:
- Hasted: +40% speed
- Shielded: absorbs the first 3 hits
- Splitting: splits into 3 small copies at 25% HP
- Vampiric: heals 20% of the damage it deals and its allies' contact damage

## Bosses

**Rules.**
- **Wind-up:** at least 0.4 s, driven by animation, with a visual and a sound cue.
- **Timing:** active hit windows last 4–10 frames, so a roll timed into the invincibility window (12 frames) always avoids them. Each move can also be avoided by movement, at a higher cost.
- **Delays:** some moves have deliberate delays that punish rolling at the start of the wind-up.
- **Grabs:** shown by a red glint 0.5 s ahead; they can only be avoided with invincibility frames.
- **The arena:** the gates close, so other enemies can't follow you in. Boss HP scales with the run's minute and your level (so over-levelling still helps).
- **Voice:** each boss has a synthesized voice with subtitles. Voice lines play on triggers with cooldowns, and never overlap.

### The Mother Mound

At 7:00, in the roofless chapel. A mountain of fused corpses carrying a pulsing brood-sac. HP 4,500 (base), with armour 2.

| Move | Wind-up | Active | Damage | Counterplay |
|---|---|---|---|---|
| Brood Slam | 0.9 s (rears up, the sac glows) | 6 frames, plus a ring expanding at 9 m/s | 28 / ring 18 | roll on impact; jump the ring (0.4 m tall) |
| Tail Sweep | 0.7 s (tail coils, low dust) | 8 frames, 200° arc at r 7 m, height 0.8 m | 22 | roll; slide under it; slide-jump over it |
| Spore Rain | 0.5 s (sac spasms) | 12 circles r 1.8 m, landing in sequence over 2 s, 4 frames each | 16 each | roll through each circle as it lands; move out of the marks |
| Burrow & Erupt | sinks over 0.6 s; tracks you for 1.5 s; **freezes 0.3 s** | 8 frames, r 3 m | 34 | roll at the freeze; or move 3 m away during the freeze |
| Brood Call (phase 2) | 1.0 s scream | spawns 8 Leapers in a ring | — | keep moving; area weapons |

**Phase 2 (at 50% HP).** Slam then Sweep with a random 0.2–0.5 s delay between them, so a panic roll after the slam gets caught by the sweep. Spore Rain gains 6 circles. Brood Call is added.

**Voice** (wet, low, maternal; pitch 0.7, formants −15%, a gurgling growl):

| Trigger | Line |
|---|---|
| intro | "Little pilgrim. You came all this way to be *tucked in*." |
| hits you | "Shh. Lie still. Mother's busy." · "There. Doesn't that feel *heavy*?" · "Hush now." |
| panic roll (a roll that ends 0.3 s or more before the hit lands) | "Rolling in the mud? I had *children* with more poise." · "Flop, flop. Like a fish on a *plate*." |
| your Stillpoint | "...Clever. Clever things taste sweeter." · "Slippery little *morsel*." |
| phase 2 | "My babies are hungry, and you're *so* well seasoned." |
| you're low on HP | "Tired? Come, rest in Mother." |
| your death | "There, there. You'll make a lovely nursery." |
| her death | "...who will feed them now?" |

### The Gilded Cantor

At 14:00, in the foundry's flooded nave. A hovering reliquary-choir of gold and bone: a ring of gilded skulls singing in harmony around a censer-heart. HP 9,000 (base); it is only vulnerable while singing or after a whiffed grab (3 s stagger).

| Move | Wind-up | Active | Damage | Counterplay |
|---|---|---|---|---|
| Hymn Beams | 0.6 s (the choir hums a rising chord; the beams draw thin) | 3 ground beams rotating 70°/s for 4 s; height 0.5 m | 12 per 0.2 s | jump each pass; roll through as one passes |
| Choir Volley | 0.5 s per wave (a downbeat) | 3 waves of a 9-projectile fan, 0.45 s apart (matching the roll's cycle) | 14 each | roll on each beat; chained Stillpoints refund charges |
| Descending Verse | marks you (a glowing sigil follows you for 1.0 s) | strikes after **0.6 or 0.9 s** (the feint: a false shimmer at 0.6 s on the late variant); 6 frames, r 2.2 m | 30 | wait for the true flash; roll at the flash, not at the shimmer |
| Silencing Grasp | **red glint**, 0.5 s | a 10-frame lunge, 5 m | 20, plus your weapons sealed for 4 s | only invincibility frames work; a whiffed grab staggers it for 3 s |
| Requiem (phase 2) | 1.5 s (the choir goes silent) | the arena ring shrinks to r 14 m with crystal walls; beams and volleys combine | — | stay central; jump-roll timing |

**Voice** (pompous, harmonised: 4 detuned voices, plus a fifth above; cathedral reverb):

| Trigger | Line |
|---|---|
| intro | "Kneel, pilgrim. The acoustics are *wonderful* down there." |
| hits you | "Flat. Painfully flat." · "A wrong note, and *you* are it." · "Again, from the top." |
| panic roll | "Off-beat again. Did no one teach you *rhythm*?" · "That's not a dance. That's a *seizure*." |
| your Stillpoint | "Hm. One correct note does not make a *song*." · "...Adequate." |
| a whiffed grab (it staggers) | "How *dare* you not be there." |
| phase 2 | "Encore? Very well. You'll be the *finale*." |
| your death | "And the crowd goes... silent." |
| its death | "I... was... *magnificent*..." |

### The Bloom Heart

Optional, in Overtime. A vast pulsing heart of fused roots in the foundry's heart. HP 30,000. It is stationary, guarded by the surge.

- It cycles the hardest patterns of both bosses: the slam rings, the beams, and the delayed Descending Verse.
- **Pulse:** every 12 s, a full-arena shockwave, shown by a visible and audible countdown (the heart's beats quicken). You can only survive it with invincibility frames: roll as the wave reaches you (8 active frames as it passes).
- **Voice** (a whisper layered from many voices, close and dry):
  - intro: "You're late. Everyone else is already *inside* me."
  - before a Pulse: "Breathe in..."
  - hits you: "Join us."
  - panic roll: "Dodge forever, then. I have nothing *but* time."
  - your death: "Welcome home."
  - its death: "...we were... so... warm..."

## Music and sound

**Music.** One `.song` per biome and per boss. Intensity 0–3 follows the size of the horde within 20 m and the boss phase; boss songs have their own layers per phase.

**Sound cues.** Every telegraph has its own sound, so wind-ups can be learnt by ear. Some key sounds:
- the Stillpoint chime
- the dodge whoosh, and a slide scrape that changes pitch with speed
- each weapon's sound, with voice budgets so 3,000 enemies don't drown the mix

**Voice lines** go on their own bus, and duck the music and effects.

## Controls

| Action | Window | Terminal |
|---|---|---|
| Move | WASD | WASD / arrows |
| Camera | mouse | `q` / `e` (turn), `r` / `f` (pitch) |
| Jump | space | space |
| Crouch / slide | ctrl or `c` (held) | `c` (toggle without key releases) |
| Dodge | shift | shift (or `x`) |
| Lock-on (bosses) | middle mouse or `t` | `t` |
| Pause | Esc / `p` | Esc / `p` |

## Stress-test targets

- **GPU, 1440p, M4:**
  - 60 fps with 3,000 animated enemies, 500 projectiles, 1,000 souls and 20k particles, lit with shadows
  - 30 fps or better in Overtime at 6,000 enemies
- **Terminal, 160×92 half-blocks:** 30 fps or better with a simplified renderer.
- **Simulation:** the full fixed step (crowds, combat, spawning) under 4 ms at 3,000 enemies.
- **Determinism:** seeded runs replay bit-exact; the GPU and headless backends give identical checksums.
