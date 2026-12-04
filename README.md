# termarc

A small game engine in Rust whose **renderer is a pluggable backend**. Games are plain systems
over an entity-component-system world; each frame they describe what to draw as data, and a
backend decides what that becomes. termarc ships three backends:
- a terminal backend (crossterm)
- a **GPU backend** (wgpu, in a window), which draws the same cells crisply and adds real pixel
  graphics, ray-traced lighting and a first-person 3D view
- a headless backend that the tests run on

It also has 2D physics with destructible terrain, particles, deterministic record/replay, and
**audio**: its own mixer with a synthesizer, generated music, effects, positional sound, and
WAV/FLAC/OGG/MP3 playback.
Three complete games are built on it, and all run in a terminal or a window:
- [Delve](games/delve), a roguelike
- [Cavefall](games/cavefall), a physics lander
- [Deepcore](games/deepcore), a first-person shooter

<table>
<tr>
<td><img src="docs/screenshots/delve-dungeon.svg" alt="Delve: the player fighting a goblin and a bat in a half-explored dungeon, remembered rooms dimmed, status panel and combat log"></td>
<td><img src="docs/screenshots/delve-targeting.svg" alt="Delve: aiming a fireball at a troll, the blast radius tinted over the map"></td>
</tr>
<tr>
<td><img src="docs/screenshots/cavefall-rescue.svg" alt="Cavefall: the lander hovering on its exhaust over a yellow rescue pad with two miners, firing a charge at a red plug of cracked rock"></td>
<td><img src="docs/screenshots/cavefall-blast.svg" alt="Cavefall: the charge shatters the plug into a cloud of dust"></td>
</tr>
<tr>
<td><img src="docs/screenshots/deepcore.svg" alt="Deepcore in a terminal: a furnace hall drawn in half-blocks, a brute approaching, the HUD below"></td>
<td><img src="docs/screenshots/deepcore-gpu.png" alt="Deepcore on the GPU renderer: the same moment at full resolution with hazard-striped walls and an arc bolt in flight"></td>
</tr>
</table>

These are real frames: each game plays the scene through the headless backend and exports it
with `CellBuffer::to_svg`. The PNG is the GPU backend's frame of the same moment, read back
from an offscreen target. Regenerate them all with `scripts/screenshots.sh`.

```sh
cargo run -p delve --release                   # the roguelike
cargo run -p cavefall --release                # the lander
cargo run -p deepcore --release                # the shooter, in the terminal
cargo run -p deepcore --release -- --gpu       # ...in a window, with mouse-look and lighting
cargo run -p cavefall --release -- --gpu       # every game takes --gpu
cargo run -p cavefall --release -- --lighting  # ray-traced lighting in the terminal (Delve too)
cargo run -p termarc-gpu --release --example gpu_bench  # GPU stress scenes against targets
cargo run -p termarc --example sound_board     # the synthesizer's presets on keys 0-9
cargo run -p termarc-audio --example song -- games/deepcore/music/core.song /tmp/core  # a song to WAVs, one per intensity
cargo run -p deepcore --release -- --mute      # every game takes --mute and --volume 0-100
cargo run -p termarc --example walker          # turn-based FOV demo
cargo run -p termarc --example bouncing        # realtime fixed-timestep demo
cargo run -p termarc --example canvas          # Braille particles + half-block sky
cargo run -p termarc --example flight          # physics, destructible rock and particles in one cave
cargo run -p termarc --example input_probe     # how this terminal reports held keys
cargo run -p termarc-term --example term_smoke # terminal backend smoke test
./scripts/ci.sh                                # the full quality gate
```

## How it works

### One frame

```
 systems ──DrawCmd──▶ Frame (z-ordered layers) ──present()──▶ Backend
    ▲                                                          │
    └──── ActionState ◀── Input ◀──────── InputEvent ◀─────────┘
```

Game code never touches a terminal. Systems in the `Render` stage record draw commands into a
`Frame` resource, the engine hands the finished frame to a `Box<dyn Backend>`, and input comes
back the other way as engine-owned `InputEvent`s. Each frame runs in this order:

1. wait (per the loop mode), swap event buffers, tick `Time`
2. feed input: update held keys, `Input` and every `ActionState`
3. `First` → `FixedUpdate` × N → `PreUpdate` → `Update`
4. apply state transitions (running their `OnExit`/`OnEnter` schedules) → `PostUpdate`
5. reset the `Frame` to the viewport → `Render` → present to the backend → `Last`
6. record or verify the replay hash, then check for `AppExit`

Commands a system queues (spawns, despawns, inserts) are applied right after it runs.

### Entities and components (`termarc-ecs`)

- **Entities** are `{index, generation}`. Despawning bumps the generation, so a stale handle is
  detected and never aliases whatever reuses the slot.
- **Storage** is one sparse set per component type: paged sparse arrays map an entity's index to
  a slot in a dense `Vec<T>`. Insert, remove and lookup are O(1); removal is a swap-remove, and
  iteration walks dense memory.
- **Queries** (`&T`, `&mut T`, `Entity`, `Option<&T>`, tuples, `With`/`Without` filters) iterate
  from the smallest participating storage and probe the rest.
- **Borrows** are checked at runtime: storages and resources live in borrow cells, so queries
  take `&World`, and a conflict such as `(&mut A, &A)` panics naming `A`. Structural changes need
  `&mut World`, so the compiler rules them out mid-iteration; use `Commands` instead.
- **Events** are double-buffered with a cursor per reader, so each reader sees each event exactly
  once, whatever order systems run in.
- The only `unsafe` hands out disjoint `&mut T` from dense storage; Miri runs over the whole ECS
  test suite in CI.

### Scheduling and the main loop (`termarc-engine`)

- A system is any `FnMut(&mut World)`; there is no parameter injection. `.after(x)` / `.before(x)`
  order systems within a stage, and `.run_if(condition)` gates them. Ordering is resolved
  when the app starts: a cycle or an unknown label is an error, not a hang.
- `LoopMode::Continuous { fps }` is a fixed-timestep accumulator. Each frame adds its real
  duration (capped at 250 ms, so a stall can't snowball) and runs as many `FixedUpdate` steps as
  fit. `Time::alpha` is the leftover fraction, for interpolating what's drawn.
- `LoopMode::Reactive` blocks on input and costs no CPU while waiting: right for turn-based
  games. `Redraw::request()` asks for an extra frame for animations.
- The clock is injected. With `ManualClock`, tests advance time exactly: one second at 60 Hz
  runs exactly 60 fixed steps.

### States

`State<S>` is a stack. `NextState` queues `set`, `push`, `pop`, `pop_to_bottom` or `reset`, and
each transition runs its `OnExit`/`OnEnter` schedules after `Update`. `in_state(S)` checks the
top of the stack, while `state_in_stack(S)` matches anywhere, so a game keeps drawing underneath
an inventory or pause overlay. Chained transitions are capped at 64 per frame, so an `OnEnter`
loop fails loudly instead of hanging.

### Input and held keys

Backends translate their events into `InputEvent`s (keys, mouse, resize, focus, close). The
`Input` resource answers "pressed this frame" and "held". Held keys work in two modes:

- `HoldMode::Exact`: the backend reports releases. The terminal backend gets them by enabling
  the kitty keyboard protocol on terminals that support it.
- `HoldMode::Repeat`: no releases. A key counts as held while auto-repeat presses keep arriving,
  and is released after a grace period without one.

`ActionMap<A>` binds key chords such as `"ctrl+s"` to your own action enum. `ActionState<A>`
then answers `just_triggered` and `held` in terms of actions, not keys.

### Rendering (`termarc-render`)

- A `Frame` is a stack of layers, each with a z-order, an optional clip rectangle and a camera
  offset. Draw commands are `Glyph`, `Text`, `Fill`, `Border` and `Tint` (recolour without
  replacing, used for highlights such as a blast radius).
- The rasteriser flattens a frame into a `CellBuffer`: layers in z-order, clipped, cameras
  applied, transparent backgrounds showing what's beneath, and double-width characters taking two
  cells. Every backend shares it, so tests see exactly the cells a terminal would show.
- Two sub-cell canvases draw pixel-like graphics in text: `BrailleCanvas` gives 2×4 dots per cell
  (one colour per cell), and `HalfBlockCanvas` gives 1×2 pixels (two colours per cell).
- `ui` has immediate-mode widgets: panels, labels, progress bars, wrapped message logs, menus.
- `CellBuffer::to_svg` exports a frame as an image. Braille, block and box-drawing glyphs are
  drawn as shapes, so the image doesn't depend on the viewer's fonts. The screenshots above come
  from it.

### The terminal backend (`termarc-term`)

- It keeps the previous frame and writes only the cells that changed. It tracks the cursor and
  the current colours and attributes, so a one-cell change costs one move plus one character.
  Each frame is a single write, wrapped in a synchronized-update sequence so terminals don't
  tear.
- 24-bit colour is downsampled to xterm-256 or ANSI-16 according to `COLORTERM`, `TERM` and
  `NO_COLOR`.
- Raw mode, the alternate screen and the keyboard protocol are restored on shutdown, on drop, and
  from a chained panic hook, so a crash never leaves the shell broken.
- Measured: a full 80×30 Delve redraw is about 3 KB, and a typical move about 270 bytes. Cavefall,
  which redraws particles every frame, averages about 370 bytes per frame at 80×24.

### Physics and destructible terrain (`termarc-physics`)

- Rigid bodies carry compound colliders made of circles, with restitution, friction, rolling
  resistance and collision layers.
- Each fixed step is split into substeps, more of them for fast bodies. Contacts are
  speculative, so a fast body can't tunnel through a thin wall, and they are resolved with
  sequential impulses. A sort-and-sweep broadphase finds the candidate pairs.
- Bodies that come to rest fall asleep and cost nothing until something touches them.
- A `CollisionEvent`'s normal is the direction body `a` was pushed, so games can read impacts
  without recomputing them.
- `Terrain` is a grid of `Empty`, `Rock` and `Bedrock` tiles. Bedrock never breaks and anchors
  everything else.
- Destruction is a loop:
  1. `blast` carves a circle of rock.
  2. A flood fill from the bedrock finds the rock that is no longer anchored.
  3. Each loose chunk becomes `Rubble`: rigid bodies built from the circles that cover its tiles.
  4. Rubble falls and collides like any other body.
  5. Once it falls asleep, its tiles are written back into the terrain, so it can be blasted
     again.

  Before writing back, rubble plans its landing on a scratch copy of the terrain, so two pieces
  never claim the same tile.
- A dirty rectangle tells renderers which tiles changed. `supported_mask` lets a game ask "would
  this fall?" without simulating it.

### Particles (`termarc-particles`)

- A fixed-capacity pool with its own seeded random generator, so effects never disturb game
  randomness and never allocate per frame.
- A `ParticleSpec` sets speed, lifetime and what happens on hitting rock: pass through, die, or
  bounce. `Emitter`s stream particles, and `burst` sprays a batch.
- Colour ramps are quantized to a few steps, so fewer distinct colours reach the terminal.

### Determinism and record/replay

- All randomness comes from seeded PCG32 generators, and all simulation runs in fixed steps.
- `App::record_to(path)` saves every input event with the frame it arrived on. Games add
  metadata, such as their seed, with `set_recording_meta`.
- Each frame, the game's `StateHash` is folded into the recording. `App::replay` feeds the inputs
  back at any speed, checks the hash every frame, and stops at the first divergence.

### Grid toolkit (`termarc-grid`)

- `Grid<T>`.
- Symmetric shadowcasting FOV: if A can see B, B can see A.
- A* pathfinding, and multi-source Dijkstra maps for chasing, fleeing and auto-explore.
- Bresenham lines.
- Map generators: rooms and corridors, BSP, cellular-automaton caves, drunkard's walk.
  `keep_largest_region` drops unreachable pockets, so every floor tile can be reached.
- An energy scheduler, so actors of different speeds interleave correctly in turn-based games.

### Pixel graphics, lighting and the 3D view

A layer can hold more than cells. All of it is backend-agnostic data:
- **Shapes:** lines, polylines, circles, discs, rounded rects and polygons.
- **Point batches:** 100k particles in one command.
- **Images:** shared, versioned RGBA buffers.
- **A `Light` scene:** occluders, point and cone lights with soft shadows, ambient.
- **A `GridView`:** a first-person view into a heightfield grid world, with textures,
  sprites, lights and fog.

Big shared data (images, occluder grids, worlds, texture sets) is a versioned handle that
records which region changed, so a GPU uploads only that.

Backends without pixels (`Capabilities::pixels` false) still show everything:
- shapes and images become Braille or half-blocks
- light becomes a CPU light map multiplied into the cells
- the 3D view becomes the CPU caster drawn in half-blocks

The CPU paths live in two crates, which are also the reference the GPU is tested against:
- **`termarc-light`:** 2D ray-traced lighting. Rays go from each texel to blue-noise points
  on each light's disc, walking the grid exactly and symmetrically, and adaptive sampling
  traces the full 16 rays only in penumbrae.
- **`termarc-raycast`:** the 3D caster. A per-pixel ray walks the heightfield (floors,
  ceilings, steps, rising doors, sky), with billboard sprites and soft shadow rays. Games use
  its `cast` for hitscan and line of sight, so you can't shoot what you can't see.

### The GPU renderer (`termarc-gpu`)

- **It runs inside the engine's loop.** `poll` pumps winit's event loop, so frame pacing,
  replays and reactive mode are unchanged, and any game runs in a window by swapping the
  backend (`--gpu`). On macOS it uses Metal; on Linux and Windows, Vulkan or DX12.
- **Cells** are a 16-byte-per-cell storage buffer drawn by one full-screen pass. Only rows
  that changed are uploaded.
- **Text and glyphs:**
  - Text is rasterised on demand by swash from bundled JetBrains Mono (with system fallback
    for CJK and emoji), into an atlas that grows and then evicts least-recently-used glyphs.
  - Braille, blocks, shades and box drawing are drawn mathematically in the shader, so they
    are pixel-exact and join seamlessly between cells at any size.
- **Bands.** A frame is split into z-bands. Cell layers become one transparent pass per band;
  between them go instanced signed-distance shapes and points, images, a light-tracing
  compute pass (8×8 tiles, culled light lists) and the per-pixel 3D caster with lighting.
  Everything is one render pass.
- **Tested against the CPU.** A CPU reference renderer gives the same image for every feature,
  and GPU frames must match it: at most 2/255 per channel on at most 0.5% of pixels, and
  exactly for procedural glyphs. A replay recorded headless verifies hash for hash on the GPU
  backend. Fault-injection tests cover lost surfaces, resize storms, zero-size grids and
  scale changes.
- **The window:**
  - Held keys are exact.
  - A game can grab the mouse for raw relative motion (`InputEvent::MouseMotion`, requested
    through `BackendRequests`).
  - `F3` shows frame, CPU and GPU times.
- **Measured** on an Apple M4, wall time from preparing the frame to the GPU finishing it:

| Scene | Time | Target |
|---|---|---|
| 100k points + 10k shapes, 1440p | 7.6 ms | 8 ms |
| Deepcore, lit, 1440p | 7.0 ms (143 fps) | 60 fps |
| 4K text grid, every cell changing | 2.8 ms (GPU work 0.65 ms) | 1 ms |
| 64 soft-shadowed lights, 1440p | 4.9 ms | 4 ms |
| CPU light map, 320×192, 16 soft lights | 7.7 ms | 5 ms |
| CPU 3D caster, 160×92 | 0.7 ms | |

### Audio (`termarc-audio`)

- **termarc's own mixer.** `Mixer::render(&mut [f32])` is the whole engine: pure and
  deterministic, so the same commands always give bit-identical sound. The device callback
  (cpal, in `termarc-audio-cpal`) calls it, and tests call it offline with `render_offline`.
- **Real-time safe.** Commands reach the audio thread over a lock-free ring. Finished
  sounds, streams and songs travel back on a second ring and are freed on the game thread.
  A counting-allocator test renders a busy mix (64 voices, streams, music, every effect) and
  asserts zero allocations and zero frees on the audio thread.
- **Sounds:**
  - Recorded audio: WAV, FLAC, OGG Vorbis, MP3 and AIFF via symphonia (`Audio::load`).
    Long files stream from a worker thread (`Audio::stream_file`).
  - Synthesized: `Sfx` recipes (oscillators, envelopes, filters, slides, arpeggios, ring
    modulation, bitcrush) written as one line of text, such as
    `wave=noise freq=700 slide=-1.2 release=1.1 filter=lowpass cutoff=2600`. Each seed gives
    a slight variation.
  - Every sound in the three games is a recipe, so there are no audio files.
- **Music.** A tracker-like `.song` text format with patterns, instruments and drums, played
  by a sequencer with sample-exact timing. Tracks are grouped into intensity layers that
  fade in and out on bar lines; songs crossfade or switch on the bar.
- **The mix:**
  - buses (music, effects, UI, ambience), each with volume, a low-pass filter and an echo
  - a Freeverb-style reverb, with sends per voice and per bus
  - music ducking under loud effects
  - a look-ahead master limiter that never clips
- **Positional sound.** `play_at` takes a position, carrying range and occlusion (0..1).
  The game decides occlusion, for example by counting walls; occluded sounds are muffled
  and quieter. Voices follow the listener and their own moves.
- **Never in the way:**
  - Tests and headless apps are silent (`NullOutput`), or record exactly what played
    (`Capture`).
  - With no device, `--mute` or `TERMARC_AUDIO=off`, a game runs silently.
  - A lost device is reopened with backoff, at whatever rate it comes back with.
  - Replays play sound at 1× and are muted at other speeds.
  - Sound never feeds back into game state: each game has a test asserting identical
    checksums with and without it.
- **Measured** on an Apple M4:
  - 128 voices with reverb, echo, ducking, the limiter and a song cost **3.3% of one core**
    (330 µs per 10 ms of 48 kHz stereo; `cargo bench -p termarc-audio`).
  - From a play call to the speaker takes at most about **45 ms**: one game frame
    (16.7 ms), the mixer's block and look-ahead (6.8 ms), and CoreAudio's default buffer
    (21.3 ms, measured by the device callback). `Audio::latency()` reports it.

### Writing a backend

A backend implements three small traits:

- `RenderBackend`: `capabilities`, `size`, `present(&Frame)`, `invalidate`.
- `InputBackend`: `poll(timeout)`.
- `Backend`: `init` and `shutdown`. Make `shutdown` safe to call twice.

To write one (`termarc-gpu` is a full example):

1. Rasterise each frame with `CellBuffer::render` and draw every glyph from a font atlas.
   Report `pixels: true` only if you also draw the pixel commands yourself.
2. Translate window events into `InputEvent`s, including key releases if you can, and report
   them in `Capabilities` so held keys become exact.
3. Check it against the facade's `backends.rs` integration test. If it shows the same cells as
   the headless backend, every game runs on it unchanged.

## Crates

| Crate | What it is |
|---|---|
| `termarc-core` | Geometry, vectors, colours, glyphs, the PCG32 random generator, errors |
| `termarc-ecs` | Sparse-set ECS: generational entities, queries, resources, commands, events |
| `termarc-input` | Backend-agnostic input events, key releases, key-chord parsing |
| `termarc-render` | Frames, layers, draw commands, rasteriser, canvases, camera, UI widgets, SVG export, backend traits, headless backend |
| `termarc-term` | Terminal backend: diffing, colour downsampling, kitty keyboard protocol, panic-safe restore |
| `termarc-engine` | App builder, plugins, scheduler, fixed and reactive loops, time, held keys, actions, state stack, record/replay |
| `termarc-physics` | Rigid bodies, circle colliders, contact solver, sleeping, destructible terrain, rubble |
| `termarc-particles` | Particle pool, bursts, emitters, colour ramps, terrain collision |
| `termarc-grid` | Grid, FOV, A*, Dijkstra maps, lines, map generators, energy scheduler |
| `termarc-light` | 2D ray-traced lighting with soft shadows (the CPU tracer and reference) |
| `termarc-raycast` | Grid-world 3D caster: heightfields, doors, sprites, lights, fog; shared `cast` |
| `termarc-gpu` | wgpu window and offscreen backends: cell pass, glyph atlas, procedural glyphs, shapes, images, light compute, 3D view, CPU reference |
| `termarc-audio` | Mixer, real-time rings, synthesizer and `Sfx` recipes, `.song` music and sequencer, effects, positional sound, decoding and streaming, the `Audio` plugin |
| `termarc-audio-cpal` | The sound-device output (cpal) |
| `termarc` | Facade crate and `prelude` |
| [`games/delve`](games/delve) | The roguelike |
| [`games/cavefall`](games/cavefall) | The lander |
| [`games/deepcore`](games/deepcore) | The shooter |

Only `termarc-term` depends on crossterm, only `termarc-gpu` on wgpu and winit (behind the
facade's `gpu` feature), and only `termarc-audio-cpal` on cpal (behind the facade's `sound`
feature, on by default). CI fails the build if any of them turns up under another engine crate. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the full design.

## Quality gate (`scripts/ci.sh`)

Every change has to pass all of these:

- `cargo fmt --check` and `clippy -D warnings`
- About 680 tests: unit, property-based, model-based, snapshot, compile-fail, terminal-emulator
  round trips, replays, GPU-vs-CPU image comparisons, and sound checked sample by sample
  (spectra, levels, timing, and what each game plays). On Linux CI the GPU tests run on
  Mesa's software Vulkan driver and must not skip.
- Release-mode soaks with invariants checked every frame: 100k frames of Delve played by an
  agent, 240k frames of Cavefall flown by a random pilot, replayed bit-exact, and Deepcore bots
  playing the decks and the arena
- A playthrough of 150 generated Cavefall caves
- rustdoc with `-D warnings`
- The backend isolation check (crossterm, wgpu, winit, cpal)
- Miri over the ECS

Line coverage is about 95%.
