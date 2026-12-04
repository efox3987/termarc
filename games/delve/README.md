# Delve

A five-depth roguelike built on termarc: find the Amulet of the Deep on depth 5.

```sh
cargo run -p delve --release -- --seed 42
cargo run -p delve --release -- --record run.replay      # later: --replay run.replay --speed 4
```


Sound: every action has its sound, placed left or right of you, over a drone that grows darker with depth. `--mute` turns it off and `--volume 0-100` sets the level.

## Controls

| Keys | Action |
|---|---|
| `hjkl` `yubn` · arrows · numpad `1`–`9` | move / attack |
| `.` or `5` | wait |
| `g` or `,` | pick up |
| `i` · `d` | use · drop |
| `>` | descend |
| `Enter`/`f` · `Esc` | fire · cancel (targeting) |
| `?` | help |
| `Q` · `ctrl+c` | quit |

## Manual playtest checklist

- [ ] Menu → `n` starts a game; `?` shows help; `Q`/ctrl+c quits and the shell is intact
- [ ] Walk with `hjklyubn`/arrows/numpad; walls block; FOV reveals, memory is dimmed
- [ ] Bump-attack a monster; message log reports damage; kills give XP and corpses
- [ ] `g` picks up; `i` uses/equips; `d` drops; fireball/confusion enter targeting (Enter/Esc)
- [ ] `>` on stairs descends; depth 5 has the amulet; picking it up shows Victory
- [ ] Resize the terminal mid-game: layout adapts, no garbage left on screen
- [ ] `COLORTERM= TERM=xterm cargo run -p delve` (16 colors) still readable
- [ ] `cargo run -p delve -- --debug-panic`, press `n`: the panic message prints on a restored terminal
