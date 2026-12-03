# termarc

A small entity-component-system game engine in Rust whose **renderer is a pluggable backend**.
It ships with a terminal backend (crossterm) and a headless backend for tests, plus two complete
games built on the engine: **Delve**, a roguelike, and **Cavefall**, a physics lander.

```sh
cargo run -p delve --release -- --seed 42     # play Delve (add --record run.replay; later --replay run.replay --speed 4)
cargo run -p cavefall --release               # play Cavefall: fly a lander through procedural caves, rescue miners, blast through rock
cargo run -p termarc --example walker          # turn-based FOV demo
cargo run -p termarc --example bouncing        # realtime fixed-timestep demo
cargo run -p termarc-term --example term_smoke # terminal backend smoke test
cargo run -p termarc --example canvas          # Braille particles + half-block sky
cargo run -p termarc --example input_probe     # how this terminal reports held keys
cargo run -p termarc --example flight          # fly, land and blast rock in a destructible cave, with exhaust, debris and sparks
cargo run -p termarc --example flight -- --record run.replay   # ...and replay it with --replay run.replay --speed 2
./scripts/ci.sh                                # the full quality gate
```

**Cavefall controls:** `w`/`↑` thrust, `a` `d`/`←` `→` rotate, `space` latch the engine, `f` fire
a mining charge, `p`/`Esc` pause, `q` quit. Land gently on yellow pads to pick up miners (3 seats),
refuel and re-arm on any pad, shatter red-brown cracked rock with a charge, and deliver everyone
to the magenta base. Flags: `--seed N`, `--scores FILE` (default `~/.local/share/cavefall/scores`),
`--record FILE`, `--replay FILE --speed X`. Held keys are smoothest in terminals with the kitty
keyboard protocol (kitty, WezTerm, foot, Ghostty, recent iTerm2); elsewhere they fall back to key
repeat, and `TERMARC_KEYBOARD=legacy` forces that.

| Crate | What it is |
|---|---|
| `termarc-core` | Geometry, colors, glyphs, deterministic PCG32 RNG, errors |
| `termarc-ecs` | Sparse-set ECS: generational entities, queries, resources, commands, events |
| `termarc-input` | Backend-agnostic input events and key-chord parsing |
| `termarc-render` | Frames, layers, draw commands, rasteriser, camera, UI widgets, backend traits, headless backend |
| `termarc-term` | Terminal backend: diffed double buffer, color downsampling, input translation, panic-safe restore |
| `termarc-engine` | App builder, plugins, staged scheduler, fixed/reactive main loop, time, actions, state stack |
| `termarc-physics` | 2D rigid bodies and circle colliders, destructible tile terrain (blasts, falling rubble that settles back), speculative contacts, friction, sleeping, collision events |
| `termarc-particles` | Pooled particles, bursts and emitters, quantized color ramps, terrain collision, Braille/half-block drawing |
| `termarc-grid` | Grid, symmetric shadowcasting FOV, A*, Dijkstra maps, Bresenham, map generators, energy scheduler |
| `termarc` | Facade crate + `prelude` |
| `games/delve` | The sample roguelike |
| `games/cavefall` | Cave-flying lander game: physics, destructible terrain, particles, replays |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design.

## Quality gate (`scripts/ci.sh`)

`cargo fmt --check` · `clippy -D warnings` · ~200 tests (unit, property, model-based, snapshot,
compile-fail, emulator round-trip, replay) · 100k-frame soak · rustdoc with `-D warnings` ·
crossterm-isolation check (only `termarc-term` may depend on it) · Miri over the ECS.

## Manual playtest checklist

- [ ] Menu → `n` starts a game; `?` shows help; `Q`/ctrl+c quits and the shell is intact
- [ ] Walk with `hjklyubn`/arrows/numpad; walls block; FOV reveals, memory is dimmed
- [ ] Bump-attack a monster; message log reports damage; kills give XP and corpses
- [ ] `g` picks up; `i` uses/equips; `d` drops; fireball/confusion enter targeting (Enter/Esc)
- [ ] `>` on stairs descends; depth 5 has the amulet; picking it up shows Victory
- [ ] Resize the terminal mid-game: layout adapts, no garbage left on screen
- [ ] `COLORTERM= TERM=xterm cargo run -p delve` (16 colors) still readable
- [ ] `cargo run -p delve -- --debug-panic`, press `n`: the panic message prints on a restored terminal
