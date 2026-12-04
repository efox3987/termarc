# Deepcore

A first-person shooter built on termarc. A mining station sits deep in the crust, overrun by
things that came out of the rock. You fight down through six decks to shut off the core. It
plays in a terminal, drawn in half-blocks, and in a window on the GPU renderer, at full
resolution with ray-traced lighting and mouse-look.

| Terminal | GPU window |
|---|---|
| <img src="../../docs/screenshots/deepcore.svg" alt="Deepcore in a terminal: the smeltery's furnace hall in half-blocks, a brute approaching, HUD below"> | <img src="../../docs/screenshots/deepcore-gpu.png" alt="Deepcore on the GPU: the same moment at full resolution, hazard-striped walls, an arc bolt in flight"> |

```sh
cargo run -p deepcore --release                  # terminal, opens on the title screen
cargo run -p deepcore --release -- --gpu         # window: mouse-look, lighting
cargo run -p deepcore --release -- --arena --difficulty hard
cargo run -p deepcore --release -- --seed 7 --record run.rec   # later: --replay run.rec --speed 2
```

Flags:
- `--gpu`: play in a window instead of the terminal.
- `--deck N` (1–6) or `--arena`: skip the title screen and start there.
- `--difficulty easy|normal|hard`
- `--seed N`
- `--scores FILE`: where high scores are kept. Default: `$XDG_DATA_HOME/deepcore/scores`, else `~/.local/share/deepcore/scores`.
- `--record FILE`, `--replay FILE --speed X`: a replay starts the way the recording did and never touches the score table.


Sound:
- Every effect is synthesized: no audio files.
- Creatures, shots and doors are heard where they are, and muffled behind walls.
- The music follows the fight.
- `--mute` turns it off, `--volume 0-100` sets the level, and `m` toggles the music in game.

## Controls

| Keys | Action |
|---|---|
| `w` `s` · `↑` `↓` | forward · back |
| `a` `d` · `,` `.` | strafe |
| `q` `e` · `←` `→` | turn (in a window the mouse turns too) |
| `r` `v` | look up · down (mouse in a window) |
| `space` · `f` · left click | fire |
| `1`–`4` · `Tab` · `z` | weapon |
| `p` · `Esc` | pause |
| `m` | music on · off |
| `Enter` | confirm · next deck · retry |
| `x` | quit |
| `F3` | performance overlay (window only) |

In a window the mouse is captured for mouse-look while you play, and released when you pause
(`Esc`) or leave the game. Shots aim horizontally, and autoaim lifts them onto a creature in
the line of fire. Terminals can't
report relative mouse motion, so the terminal uses the keyboard to turn. Held keys are exact in
terminals that speak the kitty keyboard protocol.

## How to play

- **Weapons:**
  - The rivet pistol is hitscan.
  - The scattergun fires a spread of pellets.
  - The arc cutter fires fast bolts that jump to nearby creatures.
  - The charge launcher lobs seismic charges. They blast creatures and break **cracked**
    walls, which is how most secrets are found.
- **Creatures:**
  - Crawlers swarm.
  - Spitters lob acid from range.
  - Brutes are slow and tough; they charge, and smash cracked walls.
  - The Warden waits at the core. It goes through phases and calls in crawlers.
- Gunfire is loud: it wakes everything within earshot.
- **Keycard doors:** red, blue and yellow doors need their keycard. Other doors open as you
  walk up to them.
- **Score:** kills (by kind), secrets, and a bonus for clearing a deck under par time with health
  left. Easy scores half, hard scores double. Dying offers a retry of the deck, or ends the
  run and puts it on the table.
- **The arena:** a map generated from the seed, with endless waves that grow every round.

## How it's built

- **Simulation:** everything runs in a 60 Hz fixed step with a seeded RNG, so a run is a pure
  function of its inputs. Recordings replay bit-exact on either renderer, and a test checks
  that the headless and GPU backends produce the same state checksums.
- **Movement:** kinematic circles against the grid, with sliding and step-ups. The physics
  engine isn't used for this, because shooters want crisp, predictable movement.
- **Line of sight:** hitscan, creature sight and autoaim use the renderer's own ray cast
  (`termarc-raycast`), so you can never shoot through something you can't see past.
- **Chasing:** creatures follow one shared Dijkstra map from the player's cell, recomputed when
  the player changes cells.
- **Art:** every texture and sprite is generated in code from seeded noise and signed-distance
  shapes. There are no image files.
- **Levels:** the decks are text maps in [`levels/`](levels). A test checks that each one can
  be completed, by a search that honours keycards.
