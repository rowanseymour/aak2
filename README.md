<p>
<img src="docs/banner.svg" width="100%" alt="BE|RTS">
</p>

[![CI](https://github.com/openberts/berts/actions/workflows/ci.yml/badge.svg)](https://github.com/openberts/berts/actions/workflows/ci.yml)
[![License: GPL v3+](https://img.shields.io/badge/license-GPL%20v3%2B-blue.svg)](LICENSE)
[![Bevy 0.20](https://img.shields.io/badge/bevy-0.20-232326.svg?logo=bevy&logoColor=white)](https://bevy.org)

An open source reimplementation of the engine behind [Axis & Allies (2004)](https://en.wikipedia.org/wiki/Axis_%26_Allies_(2004_video_game)) and
[Kohan II: Kings of War](https://en.wikipedia.org/wiki/Kohan_II:_Kings_of_War).

> [!IMPORTANT]
> You need your own copy of each original game you want to play. This project contains none of their code or data.

> [!NOTE]
> This is a clean-room reimplementation rather than a recompilation: it reproduces the
> original games' behavior, not their code. That behavior is written up as specs, and the code
> here is written from those specs, the data files and the games themselves, played.

## Goals

- One engine for many games: what makes a game itself comes from its data files, so the originals'
  maps and mods keep working, and new maps, mods and whole new games can be built on it.
- Axis & Allies and Kohan II each play like the original: the same rules giving the same results. Anywhere it looks or
  controls differently on purpose, that's listed in [divergences](docs/divergences.toml).
- Playable on macOS, Linux and Windows.
- Thorough documentation including [behavior spec](docs/spec/README.md), [file formats](docs/formats/README.md), [driving the game](docs/driving.md),
  [history of the engine](docs/history.md).

## Axis and Allies

<p>
<a href="docs/screenshots/main-menu.jpg"><img src="docs/screenshots/main-menu.jpg" width="32%" alt="The main menu, under the original interface"></a>
<a href="docs/screenshots/missions/allies01_el_alamein.jpg"><img src="docs/screenshots/missions/allies01_el_alamein.jpg" width="32%" alt="An artillery bunker blowing up on the beach as the British army advances on the El Alamein map"></a>
<a href="docs/screenshots/missions/allies02_guadalcanal.jpg"><img src="docs/screenshots/missions/allies02_guadalcanal.jpg" width="32%" alt="American infantry blasting the bunker that guards the Japanese base on the Guadalcanal map"></a>
<a href="docs/screenshots/missions/axis01_crete.jpg"><img src="docs/screenshots/missions/axis01_crete.jpg" width="32%" alt="German airborne infantry parachuting onto the shore on the Crete map"></a>
<a href="docs/screenshots/missions/(2v2)Berlin.jpg"><img src="docs/screenshots/missions/(2v2)Berlin.jpg" width="32%" alt="American and British troops storming a Russian base at night on the Fall of Berlin map"></a>
<a href="docs/screenshots/missions/tutorial02.jpg"><img src="docs/screenshots/missions/tutorial02.jpg" width="32%" alt="A bomber blowing up the bunker that holds a city in the second tutorial"></a>
</p>

|  | Status |
|-------------------|--------|
| Tutorials         | 🟩🟩 [2 of 2 playtested](docs/progress.md#tutorials) |
| Allies campaign   | 🟩🟩⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ [2 of 12 playtested](docs/progress.md#allies-campaign) |
| Axis campaign     | 🟩🟩⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ [2 of 12 playtested](docs/progress.md#axis-campaign) |
| Scenario maps     | ⬜⬜🟩⬜⬜⬜ [1 of 6 playtested](docs/progress.md#scenario-maps) |
| Random maps       | 🟡 Custom games against computer players, none played through |
| World War II      | 🟡 The world map's turns, moves and buying, without its battles or computer player |
| Multiplayer       | 🟡 LAN games and a standalone server, with computer players, map sending, saved games and host handover |
| Map editor        | 🟡 Basic viewing of maps and placed objects |

## Kohan II

<p>
<a href="docs/screenshots/k2-main-menu.jpg"><img src="docs/screenshots/k2-main-menu.jpg" width="32%" alt="K2's main menu, under the original interface"></a>
<a href="docs/screenshots/k2-battleground.jpg"><img src="docs/screenshots/k2-battleground.jpg" width="32%" alt="A Drauga village at the start of a match on the Battleground map"></a>
<a href="docs/screenshots/k2-skirmish.jpg"><img src="docs/screenshots/k2-skirmish.jpg" width="32%" alt="Drauga and Gauri companies fighting on the Battleground map"></a>
</p>

|  | Status |
|-------------------|--------|
| Tutorials         | 🟩⬜ [1 of 2 playtested](docs/progress.md#tutorials-1) |
| Campaign          | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ [0 of 25 playtested](docs/progress.md#campaign) |
| Scenario maps     | ⬜⬜⬜⬜⬜ [0 of 5 playtested](docs/progress.md#scenario-maps-1) |

## Modern interface

Each game can be played under its original interface, drawn from its own files as closely as we can
match it, or under a modern one of ours, which keeps the same controls but uses the whole of a wide
screen and leaves more of the map in view. Its look comes from each game's `modernui` [mod](mods/README.md).
Switch between them with **Theme** in the Video options.

The same moments under each, the original on the left:

<p>
<a href="docs/screenshots/interfaces/original-battle.jpg"><img src="docs/screenshots/interfaces/original-battle.jpg" width="42%" alt="British regiments attacking German bunkers at El Alamein, under the original interface"></a>
<a href="docs/screenshots/interfaces/modern-battle.jpg"><img src="docs/screenshots/interfaces/modern-battle.jpg" width="56%" alt="The same attack under the modern interface, showing more of the map to each side"></a>
</p>

## Running

[Releases](https://github.com/openberts/berts/releases) have builds to download for
Windows, macOS and Linux, which play both games, each with a `PLAYING.txt` that says how to start.

To build it yourself you need Rust, and on Linux the system packages listed in the
[editor's README](crates/editor/README.md). `run.sh` builds and runs the game or the
map editor, given the folder your copy of the game is installed in:

```sh
./run.sh aa --data="/path/to/Axis and Allies"
./run.sh editor --data="/path/to/Axis and Allies"
```

Set `AA_INSTALL` to that folder to leave `--data` off. Run `./run.sh` alone for
usage.

`./run.sh k2` runs K2 the same way, from `K2_INSTALL` or `--data`.

`./run.sh server` runs the [server](crates/server), which hosts a match with no window for games to
join, for example:

```sh
./run.sh server "(2v2)Berlin" --host 0.0.0.0:4000
./run.sh aa --join 127.0.0.1:4000
```

Run `./run.sh server` with no map for its options.

## Development

The code is a workspace of crates in [`crates/`](crates), from readers for the game's
file formats up to [`client`](crates/client), the program that plays
matches. [`data/`](data) holds this project's own data files, and
[`mods/`](mods) what it adds to each game, which are read after the game's.

```sh
cargo build --release
cargo test
```

Scripts and agents can play a match through its MCP tools with no window open: see
[driving the game](docs/driving.md).

For finding what's slow: the game and the server take `--perf <file>`, which keeps how
long each frame and each part of every tick takes as the match plays, `run.sh` can build the game for the [Tracy](https://github.com/wolfpld/tracy)
profiler to record, every system and each part of a tick, and
[`tools/bench.py`](tools/bench.py) times a battle's frames and ticks, or records it with Tracy.

## Contributing

Bug reports, ideas and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md),
in particular for what the clean-room approach asks of contributions.

## Legal

Not affiliated with or endorsed by TimeGate Studios, Atari, Hasbro or the
publishers of Kohan II. Axis & Allies is a trademark of Hasbro, and Kohan II
of its owners, used here only to describe which games' files these tools read.

Copyright © 2026 Rowan Seymour and contributors. Licensed under the [GNU GPL v3 or later](LICENSE).
