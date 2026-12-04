# Cavefall

A physics lander built on termarc: fly through generated caves, pick up stranded miners, blast
through cracked rock, and bring everyone to base.

```sh
cargo run -p cavefall --release
cargo run -p cavefall --release -- --seed 7 --record run.replay   # later: --replay run.replay --speed 2
```

Flags: `--seed N`, `--scores FILE` (default `$XDG_DATA_HOME/cavefall/scores`, else
`~/.local/share/cavefall/scores`), `--record FILE`, `--replay FILE --speed X`.


Sound: the engine hums with thrust and speed, charges boom where they land, rubble knocks as it falls, and the music deepens with the cave. `--mute` turns it off and `--volume 0-100` sets the level.

## Controls

| Keys | Action |
|---|---|
| `w` · `↑` | thrust |
| `a` `d` · `←` `→` | rotate |
| `space` | latch the engine on/off |
| `f` | fire a mining charge |
| `p` · `Esc` | pause |
| `Enter` | launch · next cave |
| `q` | quit |

## How to play

- Land gently (slow and upright) on **yellow** pads: the miners there walk over and climb in.
  The ship seats 3, and every passenger makes the engine weaker.
- Any pad refuels and re-arms you (6 charges); the last pad you landed on is where you respawn.
- **Red-brown** cracked rock shatters to dust with one charge. Ordinary rock carves, and whatever
  loses its support falls: rubble crushes ships and miners.
- Deliver everyone to the **magenta** base to clear the cave. Deeper caves have more miners,
  more plugs and a hungrier engine; an extra ship every 10,000 points.

Held keys are smoothest in terminals with the kitty keyboard protocol (kitty, WezTerm, foot,
Ghostty, recent iTerm2). Elsewhere they fall back to key repeat; `TERMARC_KEYBOARD=legacy`
forces that.
