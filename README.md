<p>
<img src="docs/banner-aa.jpg" width="49%" alt="AA's emblem">
<img src="docs/banner-k2.jpg" width="49%" alt="K2's emblem">
</p>

[![CI](https://github.com/rowanseymour/aak2/actions/workflows/ci.yml/badge.svg)](https://github.com/rowanseymour/aak2/actions/workflows/ci.yml)
[![License: GPL v3+](https://img.shields.io/badge/license-GPL%20v3%2B-blue.svg)](LICENSE)
[![Bevy 0.20](https://img.shields.io/badge/bevy-0.20-232326.svg?logo=bevy&logoColor=white)](https://bevy.org)

An open source reimplementation of two real-time strategy games built on the same engine,
[Axis & Allies (2004)](https://en.wikipedia.org/wiki/Axis_%26_Allies_(2004_video_game)) and
[Kohan II: Kings of War](https://en.wikipedia.org/wiki/Kohan_II:_Kings_of_War), and of that engine.
It's written in [Rust](https://rust-lang.org) with [Bevy](https://bevy.org).

> [!IMPORTANT]
> You need your own copy of each original game you want to play. This project contains none of their code or data.

> [!NOTE]
> This is a clean-room reimplementation rather than a recompilation: it reproduces the
> original games' behavior, not their code. That behavior is written up as specs, and the code
> here is written from those specs, the data files and the games themselves, played.

## Goals

- Each game plays like the original: the same rules giving the same results. Anywhere it looks or
  controls differently on purpose, that's listed in [divergences](docs/divergences.toml).
- Playable on macOS, Linux and Windows.
- Stay driven by the data files so the originals' maps and mods keep working, and new ones are easier to make.
- Thorough documentation including [behavior spec](docs/spec/README.md), [file formats](docs/formats/README.md), [driving the game](docs/driving.md).

## Axis and Allies

Started with this because this is the game I know and love.

<p>
<a href="docs/screenshots/main-menu.jpg"><img src="docs/screenshots/main-menu.jpg" width="32%" alt="The main menu"></a>
<a href="docs/screenshots/stalingrad.jpg"><img src="docs/screenshots/stalingrad.jpg" width="32%" alt="A match on the Stalingrad map"></a>
<a href="docs/screenshots/el-alamein.jpg"><img src="docs/screenshots/el-alamein.jpg" width="32%" alt="Tanks fighting on the El Alamein map"></a>
<a href="docs/screenshots/berlin.jpg"><img src="docs/screenshots/berlin.jpg" width="32%" alt="Japan's corps HQ on the Fall of Berlin map, under the original interface"></a>
<a href="docs/screenshots/normandy.jpg"><img src="docs/screenshots/normandy.jpg" width="32%" alt="A match on the Normandy map"></a>
<a href="docs/screenshots/pearl-harbor.jpg"><img src="docs/screenshots/pearl-harbor.jpg" width="32%" alt="Battleships and a carrier in Pearl Harbor"></a>
<a href="docs/screenshots/okinawa.jpg"><img src="docs/screenshots/okinawa.jpg" width="32%" alt="A town on the Okinawa map"></a>
<a href="docs/screenshots/lobby.jpg"><img src="docs/screenshots/lobby.jpg" width="32%" alt="A custom game's lobby, with each side's nation chosen"></a>
<a href="docs/screenshots/berlin-editor.jpg"><img src="docs/screenshots/berlin-editor.jpg" width="32%" alt="The Berlin map in tgeditor, with a window open on an object"></a>
</p>

|  | Status |
|-------------------|--------|
| Tutorials         | 🟩🟩 [2 of 2 playable](docs/progress.md) |
| Allies campaign   | 🟩🟦⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ [2 of 12 playable](docs/progress.md) |
| Axis campaign     | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ [0 of 12 playable](docs/progress.md) |
| World War II      | 🟡 The world map's turns, moves and buying, without its battles or computer player |
| Custom games      | 🟡 AA's maps and random maps against computer players, none played through |
| Multiplayer       | 🟡 LAN games and a standalone server, with computer players, map sending, saved games and host handover |
| Map editor        | 🟡 Basic viewing of maps and placed objects |

Each square is a mission: 🟩 once an agent has won it, 🟦 if only a person has played it through, as
[development progress](docs/progress.md) explains.

## Kohan II

Plays on the same engine as AA, so K2's maps, buildings and companies already draw, move and
fight. What's K2's own, such as designing and recruiting companies and building structures, is
tracked in [K2's issues](https://github.com/rowanseymour/aak2/issues?q=is%3Aissue%20state%3Aopen%20label%3AK2).

<p>
<a href="docs/screenshots/k2-main-menu.jpg"><img src="docs/screenshots/k2-main-menu.jpg" width="32%" alt="K2's main menu"></a>
<a href="docs/screenshots/k2-battleground.jpg"><img src="docs/screenshots/k2-battleground.jpg" width="32%" alt="A Drauga village at the start of a match on the Battleground map"></a>
<a href="docs/screenshots/k2-skirmish.jpg"><img src="docs/screenshots/k2-skirmish.jpg" width="32%" alt="Drauga and Gauri companies fighting on the Battleground map"></a>
</p>

## Running

You need Rust, and on Linux the system packages listed in the
[editor's README](crates/tgeditor/README.md). `run.sh` builds and runs the game or the
map editor, given the folder your copy of the game is installed in:

```sh
./run.sh aa --data="/path/to/Axis and Allies"
./run.sh editor --data="/path/to/Axis and Allies"
```

Set `AA_INSTALL` to that folder to leave `--data` off. Run `./run.sh` alone for
usage.

`./run.sh k2` runs K2 the same way, from `K2_INSTALL` or `--data`.

`./run.sh server` runs `tgserver`, which hosts a match with no window for games to
join, for example:

```sh
./run.sh server "(2v2)Berlin" --host 0.0.0.0:4000
./run.sh aa --join 127.0.0.1:4000
```

Run `./run.sh server` with no map for its options.

## Development

The code is a workspace of crates in [`crates/`](crates), from readers for the game's
file formats up to [`tgclient`](crates/tgclient), which plays matches, and each
game's program on top of it. [`data/`](data) holds this project's own data files, which
the programs read after the game's.

```sh
cargo build --release
cargo test
```

Scripts and agents can play a match through its MCP tools with no window open: see
[driving the game](docs/driving.md).

For finding what's slow: the games and `tgserver` take `--perf <file>`, which keeps how
long each frame and each part of every tick takes as the match plays, `run.sh` can build the games for the [Tracy](https://github.com/wolfpld/tracy)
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
