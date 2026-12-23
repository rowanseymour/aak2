# Driving the game

A script or an agent can play a match through the game's [MCP](https://modelcontextprotocol.io)
tools, from start to finish, with no window open, doing only what a person playing can:
pressing buttons, clicking the map, pressing keys and looking at the screen. The way is the
same for both games and for any map.

A run like that is a pure test: it proves a map can be played through fairly. Feature work and
bug fixing often need a scenario set up first instead, so with `--dev` the game also takes
cheats, such as raising things for any side or playing game time at once. Without `--dev` each
is refused as a cheat, so a test can't lean on one by mistake.

## Starting a match to drive

An MCP client that starts the game serves itself on the game's stdin and stdout, the game
ending when the client goes. Run it with no window or sound, and keep its options in a file of
their own so the run leaves your settings and campaign progress alone:

```json
{"mcpServers": {"aa": {"command": "target/release/aa",
  "args": ["/path/to/Axis and Allies", "tutorial02", "--headless", "--mcp",
           "--options", "/tmp/drive/options.toml"]}}}
```

A client can also attach to a game already running, given a port, at
`http://127.0.0.1:<port>/mcp`:

```sh
./run.sh aa tutorial02 --headless --mcp 4518 --options /tmp/drive/options.toml
```

Add `--dev` for the cheats. `run.sh` builds the game and hands it the map and options, with
the game folder from `AA_INSTALL` (or `K2_INSTALL`) or `--data`. Run the built program
(`target/release/aa`) with no arguments for every option it takes. Nothing can be asked of a
match another machine shares.

## Asking

Each tool is answered once what it did shows on the screen. None but `advance` waits for the
match, which plays on in real time between requests unless it's paused.

- `survey` says what the person playing can see, and what the screen has said since the last
  survey, such as messages.
- `command` gives orders, such as `move` or `recruit`, each made of the presses and clicks a
  player would make, a click on the map naming what it lands on rather than where on the
  screen it is. It answers with which were accepted; a later survey shows what came of them.
- `pause` and `speed` do what the keys do.

Those four are all a [playtester](playtesting.md#1-playing) needs, and all that's served at
`http://127.0.0.1:<port>/playtest`. The rest are for scripts, such as `press` for getting
through the menus.
[The requests module](../crates/tgclient/src/drive/requests.rs) says what can be asked, which
requests are cheats, and what comes back, [the command module](../crates/tgclient/src/drive/command.rs)
what a command takes, and [the MCP module](../crates/tgclient/src/drive/mcp.rs) what a result
holds. Requests run in the order they arrive, each once the one before has finished.

## Finding your way

A `survey` says the time, what the player has, what's selected, how the match came out once
it's over, and the things they know of, with their ids. Each of the
player's own says what orders it can be given, in the words the orders take, as selecting it
would show, with why any it can't be given now can't. `ui` lists the buttons on screen, with why any dimmed one is dimmed.

To work out what a campaign mission waits for before playing it, print its triggers from the
map file with `tgck`, which the workspace builds alongside the game, taking the map out of the
game's `Data.rwd` first:

```sh
tgck extract "$AA_INSTALL/Data.rwd" /tmp/drive tutorial02.rmp
tgck triggers /tmp/drive/Maps/Campaign/tutorial02.RMP
```

## Playing it out

- **Time**: the match plays in real time, and `speed` makes waits shorter. With `--dev`,
  `advance` plays game time at once instead and says the game time it got to.
- **Pausing**: the game plays on in real time between requests too, so something can happen
  after one and before the next. Pause it first, and the match moves only when the pause ends or
  `advance` plays it on. Orders can be given while it's paused. A scripted scene can't be paused: the pause comes once it ends.
- **Pressing what a player presses**: a mission's triggers often wait for the player to press a
  button, and the presses are heard as a player's. Playtesting a mission means pressing every
  step as a player would, on the buttons, then on what's on the map or a place there.
- **Setting up a test**: with `--dev`, cheats such as `create` raise things.
  They get to a situation quickly but skip whatever a mission's triggers would have done
  on the way there, so use them to test a game rule, not a mission's flow. Started with
  `--fog none`, a survey lists everything on the map that can be selected, whoever's it is.
- **Seeing it**: `screenshot` saves what the window would show, even with no window open. With
  `--mcp-log`, each survey also saves plans of the whole map and of what's around the camera,
  north up under a grid in the metres orders take.

## Playing a map from a script

[`tools/play.py`](../tools/play.py) is a Python module that starts a map and asks the game's
tools until its mission ends, then says how it ended; its docstring says how. Anything else
can be an MCP client of the game itself, as above. A model
[playtests a map](playtesting.md) through the game's own tools instead.

## Checking what a change draws

To see whether a change draws something differently, make a small map of just that thing, and
take the same shot of it from two builds. `makemap` makes a map from a description, which
also sets the opening view; [the bench map's](../data/aa/Maps/Bench/bench.toml) is one to
start from, and [`described.rs`](../crates/tgmap/src/described.rs) says what one can hold. The
game finds the map in the `data/` of the checkout it was built in, so put it there, without
committing it:

```sh
mkdir data/aa/Maps/Check
cargo run -p tgmap --bin makemap -- check.toml data/aa/Maps/Check/check.rmp
./run.sh aa check --seed 1 --screenshot /tmp/new.png --shot-after 5
```

Then the same from `main`:

```sh
git worktree add --detach /tmp/main main
cp -R data/aa/Maps/Check /tmp/main/data/aa/Maps/
(cd /tmp/main && ./run.sh aa check --seed 1 --screenshot /tmp/old.png --shot-after 5)
```

Look at both, or have ImageMagick mark where they differ with
`magick compare /tmp/old.png /tmp/new.png /tmp/diff.png`. Things that stand still are drawn the
same each time. Fights aren't quite, so take a second shot from one build to see how much they
vary by themselves.
