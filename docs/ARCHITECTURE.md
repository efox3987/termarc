# termarc architecture (as built)

## Layers

```
 delve (game)          ── systems: fn(&mut World)
   │
 termarc (facade, prelude)
   │
 termarc-engine        App · Plugin · Schedule/Stage · loop · Time · Input/ActionMap · State stack
   │        │
 termarc-ecs   termarc-render ── backend traits (RenderBackend, InputBackend, Backend) + HeadlessBackend
   │             │      ▲
 termarc-core  termarc-input   termarc-term (crossterm)  ← the only crate that knows about a terminal
 termarc-grid (algorithms; depends only on core)        termarc-gpu (wgpu + winit) ← the only crate that knows about a GPU
 termarc-light (2D ray-traced lighting), termarc-raycast (3D grid caster): CPU references, used by render
 termarc-audio (mixer, synth, music, effects, plugin)  termarc-audio-cpal (cpal) ← the only crate that knows about a sound device
```

`scripts/ci.sh` fails if crossterm, wgpu, winit or cpal appear in the dependency tree of any engine crate
other than their own backend.

## Decoupling: extract → command list → backend present

1. `Render`-stage systems write backend-agnostic `DrawCmd`s (`Glyph`, `Text`, `Fill`, `Tint`, `Border`)
   into z-ordered `Layer`s of the `Frame` resource, in logical cell coordinates (optionally through a `Camera`).
2. After `Render` the engine calls `Box<dyn Backend>::present(&Frame)`.
3. Backends rasterise however they like; both shipped backends use the shared `CellBuffer` rasteriser
   (z-sort, clip, translate, transparent backgrounds, wide characters).
4. `TerminalBackend` diffs against the previous buffer and writes only changed cells, tracking cursor
   and SGR pen, inside one synchronized-update block per frame; colors are downsampled per `ColorDepth`.
5. Input flows back as engine-owned `InputEvent`s. `cargo tree` in CI proves no other crate depends on crossterm.

## Frame pipeline

`wait (LoopMode)` → swap event buffers → `Time::tick` (fixed-step accumulator, 250 ms clamp)
→ consume input (Reactive mode: one command per frame) → update `ActionState`s
→ `First` → `FixedUpdate`×N → `PreUpdate` → `Update` → **state transitions** → `PostUpdate`
→ reset `Frame` to `Viewport` → `Render` → **present** → `Last` → check `AppExit`.

Commands queued by a system are flushed right after it runs.

## ECS internals

- `Entity { index: u32, generation: NonZeroU32 }`; freeing bumps the generation (slots retire on overflow).
- One `SparseSet<T>` per component: paged sparse index (1024/page) → dense `Vec<Entity>` + `Vec<T>`; swap-remove.
- Storages and resources live in `RefCell`s: queries take `&World`, borrows are checked at runtime with
  messages naming the conflicting type; structural changes need `&mut World` (or `Commands`).
- Queries: `QueryData` for `Entity`, `&T`, `&mut T`, `Option<&T>`, `Option<&mut T>`, tuples ≤ 8;
  filters `With`/`Without` (tuples ≤ 4). Iteration is driven by the smallest constraining storage.
- The only `unsafe` is in the `&mut T` fetch (distinct dense indices from a held `RefMut`); Miri runs in CI.
- `Events<T>`: double-buffered, per-reader cursors; each reader sees each event once.

## Input: presses and held keys

Backends report `InputEvent::Key` (press or auto-repeat) and, when `Capabilities::key_release`
is true, `InputEvent::KeyUp`. The terminal backend enables the kitty keyboard protocol when the
terminal answers its query (flags pushed at `init`, popped on shutdown, `Drop` and panic;
`TERMARC_KEYBOARD=legacy` opts out); shifted letters are normalised to the shifted character.

`Input::held(key)` works in two modes chosen at start from the backend's capabilities:
`HoldMode::Exact` (press until release) or `HoldMode::Repeat` (held while auto-repeat presses
keep arriving: a 550 ms grace after the first press covers the OS repeat delay, 120 ms after
repeats; tunable with `HoldTiming`). Losing focus releases everything. `ActionState::held(action)`
maps held keys through the `ActionMap`, ignoring modifiers.

## Physics (`termarc-physics`)

`RigidBody` components (dynamic, static, kinematic) with optional `Collider`s (one or more
circles: a lander is a hull circle plus two feet) and an optional `Terrain` resource of solid
unit tiles. `PhysicsPlugin`'s system, labelled `PHYSICS`, runs once per fixed step;
force-applying systems run `.before(PHYSICS)` in `FixedUpdate`.

Each step is split into up to `max_substeps` sub-steps (more when bodies move fast relative to
their size). A sub-step integrates velocities, gathers **speculative contacts** (circle–circle
through a sort-and-sweep broadphase; circle–tile, skipping faces and corners shared with a
solid neighbour so bodies don't catch on tile seams), solves normal + Coulomb friction impulses
with sequential impulses, applies restitution from the pre-solve approach speed, integrates
positions and projects out leftover overlap (positions only, so it never adds energy).
Speculative contacts let gaps close but never past contact, so nothing tunnels through a
1-unit wall even at the speed cap. Slow bodies fall asleep; impulses, fast neighbours and any
terrain edit wake them. Hits above `event_speed` become `CollisionEvent`s; `Contacts` lists
everything touching. Everything iterates in entity order, so runs are bit-identical.

**Destructible terrain** (`DestructionPlugin`). Tiles are empty, rock or bedrock. Rock stays
put while it is 4-connected to an anchor (bedrock, or any solid tile on the map border).
`blast` carves a circle and pushes nearby bodies; the detach system (before `PHYSICS`) runs a
support flood fill after any removal and turns each floating region into `Rubble` bodies:
grid-aligned 3×3 pieces, each a circle sized to fit its own box (so pieces start apart) with
rolling resistance so round shapes stop like rock. The settle system (after `PHYSICS`)
plans sleeping pieces' tiles on a scratch copy of the terrain (nearest free cell, then drop),
writes back only pieces that end up attached to supported rock (pieces resting only on bodies
stay asleep as bodies), and never fills cells under another collider. Terrain edits mark a
dirty area; only sleepers near it wake.

Bodies keep their previous pose so drawing uses `interpolated(Time::alpha)`. Units in Cavefall:
Braille dots and seconds.

## Particles (`termarc-particles`)

`Particles` is a resource holding a fixed-capacity pool (overflow is dropped and counted) with
its own seeded RNG, so effects never disturb gameplay randomness. Particles are spawned in
bursts from a `ParticleSpec` (speed range, cone, life, drag, gravity, inherited velocity,
jitter, `OnHit::{Pass, Die, Bounce}`) or continuously by `Emitter` components whose fractional
emission carries over, so the rate is exact however time is sliced. `ParticlePlugin` emits and
simulates in `FixedUpdate` (label `PARTICLES`), so effects are deterministic and replayable.
Collision is generic: `.with_solid(|t: &Terrain, p| t.is_solid(p))` reads any resource, so the
crate doesn't depend on physics. Colors come from `ColorRamp`s quantized to a few steps, which
keeps terminal redraws cheap: the cross-crate blast test (500+ debris particles, rubble,
destructible terrain) peaks at ~6 KB per frame and averages ~1.4 KB.

## Record and replay (`termarc-engine::replay`)

A frame's outcome depends only on the world before it, the input events it consumed and the
time since the previous frame (`Time` starts with no previous reading, so only deltas matter;
they decide how many fixed steps run). `App::record()` / `record_to(path)` stores per frame the
delta (nanoseconds) and the consumed events, plus the start-up viewport and hold mode, in a
line-based text format (`termarc-replay 1`). `App::replay(recording, options)` feeds those
back instead of the clock and the backend's input; the backend still renders and can abort
(close / ctrl+c). Playback speed only changes real-time pacing, never the result.
`ReplayEnd::Continue` hands control back to live input with game time continuing smoothly.

`App::checksum(fn(&World) -> u64)` (with the stable FNV `StateHash`) stores a state hash per
frame while recording and verifies it while replaying; `ReplayStatus::diverged_at` names the
first frame that differs. `record_to` also saves from `Drop`, so a session that panics leaves
its recording behind for reproducing the bug. Requirements for exact replays: seeded RNGs, no
wall-clock reads in systems, iteration in deterministic order (all termarc crates comply).

## Cavefall (`games/cavefall`)

A lander game exercising physics, destruction, particles and replay. Levels are 320×192 dots:
a coarse cellular-automaton cave, A* routes linking the start, fuel and target pads (never
through a pad's footprint), upscaled with noisy smoothed edges, a 9-dot-radius corridor
carved along the routes, pad chambers with flat bedrock pads, and a bedrock frame; a proptest
checks over thousands of seeds that every level is flyable (a clearance flood fill from the
start reaches every pad). The ship is a compound collider (hull + two feet); `ship::judge`
turns each fixed step's collision events and contacts into flying / landed (once per
touchdown, on a pad or bare rock) / crashed (hard landing, hull strike, tipping over, rubble).
Each cave also has one or two rescue pads with stranded miners (`rescue` module): landing on
their pad makes them walk over and board (3 seats; each passenger weakens engine and rotation by
20%), leaving early sends them back, landing at the base delivers them (500 each), and the cave
is cleared once nobody is left waiting or aboard; a crash loses everyone aboard.
The ship also carries 6 mining charges (`charges` module, `f` to fire, re-armed on any pad):
they detonate on rock or after a 2 s fuse, carving a crater with the engine's `blast` and letting
`DestructionPlugin` drop whatever lost its support. Caves seal the tunnel to the base with plugs
of cracked rock (drawn red-brown; generation adds plugs until the base is really cut off, and the
level proptest checks every pad is reachable once they're blasted). Any charge that reaches a
plug shatters all of it to dust (no rubble), and generation rejects plugs that hold up more than
40 tiles of rock, so opening a plug can't bring the roof down onto another tunnel; the
`playthrough` test blasts and clears real generated caves to check exactly that. Blasts kill miners within
10 dots and destroy a ship within 8 (only while flying: a late blast can't undo a cleared cave);
falling rubble crushes miners and ships below.
Progression (`progress` module): `Difficulty::for_cave(n)` drives generation and flight. Cave 1
has one rescue pad and no plugs; deeper caves get a second rescue pad, more miners per pad, more
plugs and a faster fuel burn (capped at 1.8×). Clearing a cave adds a tally (landing, fuel left,
seconds under par, a bonus for losing nobody); every 10,000 points earns a ship (up to 6). Runs
end in a top-5 high-score table saved to `$XDG_DATA_HOME/cavefall/scores` (or `--scores FILE`),
written via a temp file and rename; replays never load or save it, and a failed save is shown
on the game-over screen rather than crashing the game.
All gameplay runs in `FixedUpdate`, so sessions replay exactly (`--record` / `--replay`).
The camera scrolls in whole-cell steps outside a dead zone; a random-pilot session averages
~0.3 KB per frame of terminal output.

## State machine

`State<S>` is a stack. `NextState` queues `set`, `push`, `pop`, `pop_to_bottom`, `reset`; transitions run
`OnExit`/`OnEnter` schedules after `Update` (chains allowed, capped at 64 per frame). `in_state` matches the
top; `state_in_stack` matches anywhere (draw gameplay under overlays).

## Delve

Bottom state `Playing` with `Inventory`, `Targeting`, `Help`, `Dead`, `Victory` overlays. Turns use
`EnergyScheduler<Entity>`: the player's action spends energy, then monsters act until the player is ready
again — all within one frame. Monsters chase on a Dijkstra map; FOV is symmetric shadowcasting, so
"monster sees player" == "player sees monster".

## Pixel graphics, lighting and the 3D view (`termarc-render`)

Beyond cells, a layer can hold:
- shapes: lines, polylines, circles, discs, rects, rounded rects, polygons
- point batches
- images
- a `Light` scene
- a `GridView` (a first-person view of a grid world)

Each of these is plain data. The heavy shared things are versioned handles with change
tracking (`Image`, `Occluders`, `GridWorld`, `TextureSet`): a backend remembers the version it
last saw and uploads only the region changed since then.

`Capabilities::pixels` says whether a backend draws pixels. When it doesn't, the shared
rasteriser falls back:
- shapes and images become Braille or half-blocks, per the layer's `PixelFallback`
- light becomes a CPU light map at cell resolution, multiplied into fg/bg and quantised to 32
  levels so slow flicker doesn't flood the terminal
- a `GridView` becomes the CPU caster drawn in half-blocks

A game can also branch on `pixels` to keep a hand-tuned terminal look. Cavefall does this.

### `termarc-light`: 2D ray-traced lighting

For each texel and each light in range, rays go to points on the light's disc, using a fixed
16-sample blue-noise pattern rotated per texel by a hash. Each ray walks the occluder grid
exactly (`Walk`).
- **Symmetric walks:** a step compares cross-multiplied distances to the next boundaries,
  recomputed from the start, so A→B and B→A cross the same cells.
- **Corners:** a ray through a corner is blocked only when both side cells block.
- **Adaptive sampling:** 2 rays first; if they agree, the texel is fully lit or shadowed.
  Otherwise all 16 are traced (the penumbra).
- **Falloff:** inverse-square, windowed to zero at the radius, times an optional cone.

Rows are traced in parallel, dealt round-robin to threads.

### `termarc-raycast`: the grid-world caster

A per-pixel ray walks a heightfield grid. Each cell has:
- floor and ceiling heights
- wall, floor and ceiling textures
- a door that rises into the ceiling
- a sky flag

Sprites are camera-facing billboards, depth-tested against the hit distance. Hit points get
Lambert shading and soft shadow rays toward `Light3`s through the same traversal, then fog.
`view_pixel` maps a pixel exactly as the GPU shader does. `cast` and `traverse` are public, so
games use the renderer's own ray for hitscan and line of sight.

## The GPU backend (`termarc-gpu`)

**Loop.** winit runs inside the engine's loop: `GpuBackend::poll(timeout)` pumps the event loop
(`pump_app_events`) and returns queued events, so pacing, replay and reactive mode are
unchanged. The backend consumes F3, which toggles the timing overlay.

**Frame plan.** `FrameRenderer::prepare` splits the frame into z-bands. Each run of cell-only
layers is one band; pixel layers in between become steps:
- **Cells:** full-screen triangle over a 16-byte-per-cell storage buffer. Only changed rows
  are uploaded.
- **Shapes and points:** instanced, with signed-distance anti-aliased edges. Polygons are
  tessellated by lyon.
- **Images:** a texture per image; only changed regions are uploaded.
- **Light:** a compute pass with 8×8-tile light culling. It writes an RGBA16F map sized to the
  occluder grid, composited by `2·src·dst` blending.
- **Grid view:** a full-screen per-pixel caster with lighting, writing depth for the sprites.

Everything is drawn in one render pass (plus the light compute pass) into an sRGB target.

**Glyphs.**
- Text is rasterised by swash on demand from the bundled JetBrains Mono, with system fallback
  fonts.
- Glyphs are packed into an atlas that grows, then evicts least-recently-used entries (never
  the current frame's).
- Braille, blocks, shades and box drawing are drawn procedurally in the shader, pixel-exact
  and seamless.

**Correctness.** `reference` is a CPU renderer with the same semantics. Every GPU feature is
tested against it: at most 2/255 per channel, with at most 0.5% of pixels over that; exact
for procedural glyphs.

**Recovery.** When the surface is lost or outdated, the backend reconfigures it and
`invalidate()`s, so the next frame re-uploads everything. Fault-injection tests check that
recovery draws the same pixels as an uninterrupted renderer. They also cover:
- resize storms
- zero-size grids
- font-size (scale-factor) changes mid-run

**Timing.** `GpuTimer` reads timestamp queries back asynchronously. `examples/gpu_bench.rs`
times the stress scenes against the targets.

## Deepcore (`games/deepcore`)

**Simulation.** A 60 Hz `FixedUpdate` with a seeded `GameRng`. `First` reads controls; mouse
motion accumulates there until the next fixed step consumes it. Pieces:
- **`world`:** kinematic circle movement (sub-stepped push-out, step-up 0.3, radius 0.25);
  doors animate and block until open.
- **`combat`:** hitscan with horizontal autoaim through `raycast::cast`, projectiles,
  blasts that break cracked cells (bumping the world's version), and armour that takes a
  third of damage.
- **`enemies`:** one shared Dijkstra map from the player's cell. AI states are idle, alert
  (sight or noise), hunt, attack, pain and death; `think` returns deeds that `game` applies.
- **`progress`:** difficulty, scoring, the high-score file and the generated arena.

**States.** `GameState`: Title → Playing ⇄ Paused → Dead / DeckClear / Victory.

**Content.**
- Six decks as text maps in `levels/`, each checked completable by a search that honours
  keycards.
- 16 procedural textures and SDF-painted sprites; no image files.

**Rendering.** `view::grid_view` builds a `GridView` from the world each frame. The HUD is
cells, so it is identical on both backends.

**Determinism.** A bot soak checks invariants every frame and determinism across runs, and
the headless and GPU backends must produce identical state checksums.

## Audio (`termarc-audio`, `termarc-audio-cpal`)

```
 game systems ──► Audio (resource): play / play_at / set / stop / music / listener / buses
                    │  Stage::Last: flush pending commands (a full ring drops plays, defers the rest)
                    ▼  rtrb SPSC ring (preallocated)
 audio thread:  Renderer → Mixer::render
                  ├─ voices: buffer or stream source, pitch (linear interp), fades, pan,
                  │          spatial gain/pan per block, occlusion low-pass, reverb send
                  ├─ sequencer: songs → synth/drum voices on the Music bus, intensity layers
                  ├─ buses: Music · Sfx · Ui · Ambience → filter → delay (+ reverb send)
                  ├─ ducker (Sfx level → Music gain) · reverb · master gain · limiter
                  └─ retired sounds/streams/songs ──► return ring ──► freed on the game thread
                    │
        AudioOutput: CpalOutput (device) · NullOutput (silent) · Capture (tests: logs + samples)
```

**The mixer is pure.** It is plain data and maths, with no threads, clocks or I/O.
- `render_offline(rate, voices, &[(frame, Command)], frames)` applies each command on its
  exact frame.
- Rendering in blocks of any size gives identical samples.
- Every audio test is built on this, the same way the GPU work is built on its CPU
  reference.

**Determinism boundary.** The `Audio` resource only collects commands, and nothing on the
audio side writes to the world. Games produce sound in one of two ways:
- They observe state once per rendered frame. Cavefall does this entirely, and Deepcore
  does it for creature modes, doors and pickups.
- They push explicit events from gameplay into a queue owned by the sound system (Delve's
  actions; Deepcore's shots and blasts).

Either way, a test per game runs hundreds of frames with and without sound and compares the
state checksums.

**Real time.**
- The audio thread never locks, allocates or frees. Pools, scratch buffers, effect delay
  lines and the retired list are all sized in `Mixer::new`.
- Sound data is `Arc<[f32]>`: playing clones the `Arc`, and finishing hands it back.
- `tests/alloc.rs` asserts zero allocator calls per block under load.

**Resilience.**
- A failed open falls back to `NullOutput`.
- A lost device is reopened with backoff (1 s doubling to 10 s). The new mixer runs at the
  device's new rate, and the whole mix is re-sent to it: bus volumes, filters, delays,
  sends, reverb, ducking, the limiter, the listener, the song and its intensity.
- A stream that fails to decode part-way plays what it decoded and then ends; underruns play
  silence and are counted.

**Music.** A `.song` text file is compiled on the game thread into note events with exact
frame offsets (`step_frame(k) = round(k * frames_per_step)`, so there is no drift).
- Intensity changes wait for the next bar line and fade over a beat.
- A song change can wait for the bar line and crossfades with equal power.

**Positional sound.**
- `Listener` holds a position plus forward and right vectors. `Listener::screen` is for
  y-down grid worlds, and Deepcore's matches its camera.
- Gain is `near / distance`, fading to silence between `far / 2` and `far`.
- Pan is the sideways component of the direction, narrowing inside `near`.
- Occlusion maps to a low-pass cutoff (20 kHz to 500 Hz) and up to half the gain.

**Per game:**
- **Deepcore:** occlusion counts the solid cells (at ear height) crossed between the player
  and the source. Its three songs follow how many creatures hunt nearby.
- **Cavefall:** pans on the x axis, and rate-limits rubble knocks with a token bucket. Its
  music follows depth.
- **Delve:** plays one sound per action, placed beside the player, over a drone that
  deepens with depth.

**Cost** (M4): 128 voices with every effect and a song take 330 µs per 10 ms, 3.3% of one
core. Filter, pan and occlusion coefficients are cached against their last input, so a
steady voice does no transcendental maths per sample.
