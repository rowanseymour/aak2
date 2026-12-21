# Driving the game

A script or an agent can play a match through the game's [MCP](https://modelcontextprotocol.io)
tools, from start to finish, with no window open, doing only what a person playing can:
pressing buttons, clicking the map, pressing keys and looking at the screen. The way is the
same for both games and for any map.

A run like that is a pure test: it proves a map can be played through fairly. Feature work and
bug fixing often need a scenario set up first instead, so with `--dev` the game also takes
cheats, such as raising things for any side or seeing through the fog. Without `--dev` each is
refused as a cheat, so a test can't lean on one by mistake.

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

Each request is a tool, answered once what it did shows on the screen, together with what the
screen has said since the call before, such as messages. Orders, such as `move` or `recruit`,
are given in `turn`, each made of the presses and clicks a player would make, a click on the
map naming what it lands on rather than where on the screen it is; `turn` gives a list of
them, plays the match on until something needs the player and looks, in one call: how a
model plays, as [playtesting](playtesting.md#1-a-turn) says. With `at_most` 0 it gives them
without playing on.
[The requests module](../crates/tgclient/src/drive/requests.rs) says what can be asked, which
requests are cheats, and what comes back, and [the MCP module](../crates/tgclient/src/drive/mcp.rs)
what a result holds. Requests run in the order they arrive, each once the one before has
finished, so a client that waits for every answer before its next request always knows where
the match stands.

## Finding your way

`look` says what the person playing can see: the time, what they have, what's selected, the
buttons on screen, and the things they know of, with their ids, which clicks take. Each of the
player's own says what orders it can be given, in the words the orders take, as selecting it
would show, with why any it can't be given now can't. `ui` lists the buttons alone, with why
any dimmed one is dimmed.

To work out what a campaign mission waits for before playing it, print its triggers from the
map file with `tgck`, which the workspace builds alongside the game, taking the map out of the
game's `Data.rwd` first:

```sh
tgck extract "$AA_INSTALL/Data.rwd" /tmp/drive tutorial02.rmp
tgck triggers /tmp/drive/Maps/Campaign/tutorial02.RMP
```

## Playing it out

- **Time**: `advance` plays game time at once, however long, so a script needn't wait for it,
  and says the game time it got to. `play_on` plays it on until something needs the player.
- **Pausing**: the game plays on in real time between requests too, so something can happen
  after one and before the next. Pause it first, and the match moves only when `advance` plays
  it on.
- **Pressing what a player presses**: a mission's triggers often wait for the player to press a
  button, and the presses are heard as a player's. Playtesting a mission means pressing every
  step as a player would, on the buttons, then on what's on the map or a place there.
- **Setting up a test**: with `--dev`, cheats such as `create` raise things and change who plays
  whom. They get to a situation quickly but skip whatever a mission's triggers would have done
  on the way there, so use them to test a game rule, not a mission's flow.
- **Seeing it**: `screenshot` saves what the window would show, even with no window open, and
  `minimap` and `overhead` a plan of the whole map and of what's around the camera, in flat
  colours whose key their answers give, or, asked, the minimap as the player sees it and the
  world rendered straight down, all north up under a grid in the metres orders take.

## Playing a map from a script

[`tools/play.py`](../tools/play.py) is a Python module that starts a map and asks the game's
tools until its mission ends, then says how it ended; its docstring says how. Anything else
can be an MCP client of the game itself, as above. A model
[playtests a map](playtesting.md) through the game's own tools instead.
