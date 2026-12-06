# Desklings

A tiny Digimon / Monster Rancher–style pet that lives on your Windows taskbar. Feed it, train it, battle wild monsters, and steer it down one of several evolution paths. When its life runs out it retires to the Hall of Fame, and its egg carries some of its strength into the next generation.

It's a single ~200 KB native executable written in Rust against raw Win32 APIs. It uses about 1.5 MB of private memory.

![The monsters](docs/sprites.png)

## Download

Grab `desklings.exe` from the [latest release](https://github.com/AndruC/desklings/releases/latest) and run it. There's no installer. To have it start with Windows, put a shortcut in `shell:startup`.

The exe isn't code-signed, so Windows SmartScreen may warn you the first time. Click **More info → Run anyway**.

## Features

- **Lives on your taskbar.** Always on top. Clicks pass through the transparent parts, and it never steals focus from your work: after the right-click menu closes, focus goes back to where it was. Drag it anywhere, even to another monitor, and it drops back down. Pixel art is scaled in whole pixels to your main display's DPI, so it stays crisp there (a second monitor with a different scale setting may show it slightly soft).
- **Needs:** hunger, happiness and energy. Feeding and playing take time: a meal lasts up to 5 minutes and a game up to 3, and what they give trickles in as they go, so there's no doubling up. Training, battling or lights out cut them short, keeping what it's had so far. It poops a few minutes after eating, and the poop stays where it was dropped. Click a poop to clean it up.
- **Stats:** Stamina, Power, Defense, Speed and Wisdom, each up to 999.
- **Training:** five drills (Run, Lift, Endure, Study, Swim). A drill takes 2 minutes, and the monster gets on with it while you work. You can still clean up during a drill, but everything else waits until it's done. Happy monsters train better, unhappy ones slack off, and sometimes you get a *Great!* session.
- **Battles:** a wild monster walks up and the two auto-battle with HP bars. Win three at a rank to climb E→S, then on through the Master league (Master I–V). From Rank S on, the third win of each rank has to be a title match against that rank's champion, who fights at the next rank's strength.
- **Rivals:** monsters from your Hall of Fame come back for a rematch (about one battle in four) once you reach a rank whose wild monsters are about as strong as they were. They wear their true colours, unlike wild monsters, and beating a champion or a rival earns a bigger stat bonus.
- **Evolution:** 16 species across Egg → Fresh → In-Training → Rookie → Champion → Ultimate. The path depends on which stats you train, how well you look after it, and how many battles it has won.
- **Lifespan and retirement:** a monster starts with two weeks to live. Every day without a care mistake adds half a day, so a well-kept monster lives up to about four weeks. Care mistakes and overwork shorten it. Days with the app closed count as good days, so closing it for a while is never punished, and if its life would run out while you're away it waits for you: you get three days to say goodbye (once per monster). Grumbloo, the neglect evolution, lives a quarter less. Time away of more than half an hour (app closed or PC asleep) counts as a full night's sleep. When you leave the computer on but step away (screensaver, locked, or 10 minutes without input) it dozes off and its needs drift gently. It wakes when you're back and gives you a few minutes before it poops. Retirees enter the Hall of Fame, and the next egg inherits a tenth of their stats (up to +50 each).
- **Saves automatically** to `%APPDATA%\desklings\`. While it's closed, needs drain gently and never fall below a safe minimum.

## Evolution tree

```
Egg → Blip → Blop ─┬─ Raptin  (Power)              ─┬─ Pyrorex   (Power ≥ Defense)    ─┐
                   │                                └─ Cragdon   (Defense > Power)    ─┴─ Infernax
                   ├─ Fluffin (Speed / Wisdom)     ─┬─ Galewing  (Speed ≥ Wisdom)     ─┐
                   │                                └─ Mystifur  (Wisdom > Speed)     ─┴─ Seraphox
                   └─ Shellby (Defense / Stamina)  ─┬─ Bulwark   (Defense ≥ Stamina)  ─┐
                                                    └─ Tidecrest (Stamina > Defense)  ─┴─ Titanshell

Any Rookie with 5+ care mistakes or under 150 total stats → Grumbloo
```

| Stage | Reached after | Notes |
|---|---|---|
| Fresh | 1 minute | Hatches |
| In-Training | 10 minutes | Can battle from here |
| Rookie | 1 hour | Branch chosen by its best stat |
| Champion | 1 day | Branch chosen by stats; bad care → Grumbloo |
| Ultimate | 3+ days | Needs 1000+ total stats, 5+ wins, ≤ 3 care mistakes |

A **care mistake** is ignoring a call for 10 minutes. It calls for you when its stomach or its happiness is empty, or when it needs to go and there are already three poops down, and the bubble over its head shows what it wants while the menu shows how long you have left. Only minutes you're using the computer count: the clock stops while you're idle for a minute or more, away, or the app is closed, and while it's asleep. Each call is one mistake at most, and a need has to climb back above a quarter full before it can call again.

## Battle ranks

| Rank | Wild monsters' total stats | Title match to move up |
|---|---|---|
| E · D · C · B · A | 60 · 130 · 230 · 360 · 520 | none, three wins each |
| S | 750 | Titanshell the Gatekeeper |
| Master I | 950 | Seraphox the Silver Sage |
| Master II | 1250 | Infernax the Ash King |
| Master III | 1650 | Titanshell the Living Island |
| Master IV | 2150 | Infernax the Undying Flame |
| Master V | 2750 | none, it's the top |

A champion fights with the next rank's total, so it's a real step up. Lose and it waits for you to train and try again.

## Controls

| Action | What it does |
|---|---|
| Left-click | Pet it |
| Drag | Pick it up and move it |
| Right-click | Stats and actions: Feed, Train, Battle, Play, Clean up, Lights out, Put up a fence, Evolution guide, Hall of Fame, Retire, Start over, Quit |
| Click a poop | Clean it up |
| Drag the fence post | Move the fence. Your monster stays between the post and the edge of the screen. Take it down from the menu |

## Building

Requires Windows and a Rust toolchain (stable, 2021 edition).

```sh
cargo build --release
target\release\desklings.exe
cargo test   # game-rule unit tests
```

Only one copy runs at a time. To start it with Windows, put a shortcut to the exe in `shell:startup`.

## Project layout

| Path | Contents |
|---|---|
| `src/main.rs` | Windows, rendering, animation, input, menus, training and battle scenes |
| `src/monster.rs` | Species table, evolution rules, training and battle maths (no Windows code; unit tested) |
| `src/pet.rs` | The pet's state, lifespan, save file and Hall of Fame |
| `src/sprites.rs` | All pixel art as text grids |
| `tools/sprite_sheet.py` | Validates the sprites and renders `docs/sprites.png` (needs Pillow) |

## Save files

Saves live in `%APPDATA%\desklings\`:

- `state.txt` is the current pet, as plain `key=value` lines.
- `halloffame.txt` has one line per retired monster.

Delete `state.txt` to start completely fresh.

## License

MIT. See [LICENSE](LICENSE).
