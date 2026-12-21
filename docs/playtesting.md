# Playtesting with a model

A plan for a model to playtest a map as a person would: reading what the screen tells them,
deciding, and pressing buttons and clicking the map, with nothing done through verbs a player
doesn't have. The point is to test the game, not the model, so the model is told whatever helps
it play. It's for both games, on any map, under either interface, and builds on
[driving the game](driving.md).

## Why not playthrough files

Playthrough files and the `--record` recorder press what was pressed, where it was. They get
through the tutorials, and break within minutes of a battle:

- `action.N` is a slot, and what's in a slot depends on what's selected.
- Things made in play take ids from one count shared by everything the map makes, so another run
  gives them other ids.
- A click on the ground is only right while the battle stands as it did.

So they go. Instead, something decides each step from how the match stands: a model, or a
script that looks before it acts. Both play a turn at a time through the game's `turn` tool.

## 1. A turn

A person playing looks, gives a few orders, and watches until something needs them. The game's
`turn` tool is that loop in one call: it takes a list of orders, plays the match on until
something needs the player, and replies with what they'd now see. So a map takes a call per
decision rather than a call per click, and waiting, which is most of a match, happens in the
game rather than in calls.

```
turn(orders=[...], special=..., open=..., until=..., at_most=60, why="...")
  → each order's result, why play stopped, what was said, what changed
```

A turn with no orders is a wait, and one that plays no time only gives orders.

A turn is given in what's to be done, never in what's pressed: buttons, clicks and keys are the
game's business, and its orders press them. Orders go to the player's things, in the words
each thing's `orders` in [`look`](#look) list; beside them, a turn can call in a special
operation, open a panel, point the camera, skip a scene and ask what an order would cost. For
example:

```json
{"orders": [{"things": [3868, 5717], "do": "move", "at": [150, 128]},
            {"things": [1220], "do": "recruit", "what": "rus-truck-ammo"},
            {"things": [3868], "do": "formation", "what": "regiment-column"}],
 "special": {"op": "rus-supply-drop-tutorial", "at": 2146},
 "open": "messages"}
```

A panel left open is closed at the start of the next turn, so the map always takes the turn's
clicks.

### Orders

Each order makes the presses a person would make, each an ordinary request of the game's
[driving interface](#the-driving-interface) through the same queue, and reads only what `look`
gives, never the sim. So an order can't do anything a player couldn't, and meets the same
refusals. Some look between their steps, such as for the panel a press opens.

| Asked | Presses | Its result, once |
|---|---|---|
| `do: select` | a left click on the first thing, a shift-click on the rest | they're selected |
| `do: move`, `at` | select them, a right click on the target | the order shows on them |
| `do` an action, such as `kill` or `unpack`, `at` if it takes one | select them, press `action.<action>`, a left click on the target if it takes one | the order shows on them: they move, or without a target, they stop, start or go, or the action buttons change |
| `do: recruit`, `what`, `at` if it's delivered | select the building, press `action.recruit` (or `action.recruit-location`), press its entry for `what`, a place if it's delivered | it's paid for |
| `do: build`, `what`, `at` | select the builder, press `action.construct`, press `action.construct.<template>`, a left click on the site | the site is laid, with its id, or the builder sets out to lay it |
| `do: research`, `what` | select the building, press `action.research`, press `action.research.<technology>` | it's begun |
| `do: formation`, `what` | select them, press `formation.picker` where the formations are behind it, press `formation.<formation>` | they're in it |
| `special`: `op`, `at` | press `special_op.<op>`, a left click on the target | it's given |
| `open` | press `panel.<panel>` | it's open |
| `explain`: orders or special operations | select what an order's for and open its menu, hover over its button | with its tooltip, such as what it costs |

A target is a thing, a place, or a place beside a thing, since models place things by what's
there far better than by coordinates. A click names the thing or ground it lands on rather
than where it's drawn, so it reaches anywhere on the map; one on a thing out of sight is
refused. That leaves picking and hit-testing to tests of the interface itself.

Orders run in turn and don't hang on each other: a refused one doesn't stop the rest. Each
result is ok, with what it found, such as the ids it selected, or refused at the first press
that couldn't be made, with its kind and why, such as a button that isn't there or is dimmed.
That press is part of the test, so an order never falls back to a verb that skips the
interface. An order never waits for what takes a while to come about: a buy that's short of
money is refused at once, saying by how much, and a recruit is done once it's paid for. A later
reply says when it's out, with its id.

The game also serves each order, and each of its requests, such as `press` and `click`, as a
tool of its own, for scripts that test the interface itself.

### Playing on

After the orders, the match plays on until one of these, checked in the game as it plays:

- Without `until`, what a player would turn to: an objective that comes or changes, a message
  or subtitle, one of the player's things attacked or lost, something moving as play began
  stopped, something made coming out, or an enemy's thing first in sight.
- With `until`, only what it names, such as an objective's standing, a thing idle, money
  reaching an amount or a time.
- `at_most` game seconds gone, or the match over.

What it watches it learns from what `look` shows, never from what the fog hides. The reply says
what stopped it, such as `attacked 13402`. Playing on is the driving interface's `play_on`,
which looks between slices of game time: paused, it plays each slice itself; in real time, it
watches the match play.

### The reply

The reply is JSON: each order's result, and of the rest asked, why play stopped, what the
screen has said, and the whole of the next [`look`](#look) apart from its buttons, so a turn
never needs a look of its own and each reply stands on its own. For example, cut down:

```json
{"orders": [{"do": "move", "ok": [13399]},
            {"do": "recruit", "refused": {"error": "dimmed", "why": "Need 150"}}],
 "played": {"from": 10.3, "to": 28.1, "stopped": [{"why": "attacked", "thing": 13402}]},
 "look": {"time": 28.1, "paused": true,
          "things": [{"section": "mine", "template": "usa_rifle", "id": 13402,
                      "at": [44, 152], "units": 5, "health": 0.62, "moving": false}]},
 "heard": [{"event": "objective", "at": 22.5, "name": "take_bunker", "standing": "active"}]}
```

- With `--mcp-turns`, a turn adds `pictures`: the files a screenshot, and plans of the whole
  map (`minimap`) and of what's around the camera (`overhead`), were saved to after the turn,
  in the folder it names, for the model to read or leave. The plans are north up under a grid
  in the metres orders take, in flat colours, showing only what `look` lists, with their
  colour keys and the ids they drew beside the files. They're for finding the way and seeing
  what's there; ids and places to give orders still come from the things listed.
- What the map places has the same id in every run, and what's made in play is known by the id
  a reply gives it, in the message that it's out or among the player's things.

### Who talks to it

A model plays through the game's own tools, over HTTP (section 3). A script plays through
`tools/play.py`, a thin client of the game's MCP, as a Python module and as lines of JSON on
stdin and stdout. Neither has orders of its own, so a new order in the game reaches both
with no change to either.

`tools/play.py` starts a map with no window, plays it turn by turn until the
match ends, then quits and says how it ended: when the match is over, when the game time set
for the map runs out, on a crash, or once a unit is stuck, which it tells from what the game
shows alone unless the game takes cheats. A run that doesn't end with the player winning leaves
a screenshot, a save and the game's log.

## 2. What the game gives it

### Button names

`ButtonId`s are named for what they do, such as `lobby.ready` or `worldwar.buy.<kind>`, never
for where they are. Buttons that hold something from the data are named by it:

- The action grid's, by what fills them, in the data's own words: an order or menu by its
  command, such as `action.kill` or `action.recruit`, and an entry of a menu by its template or
  technology too, such as `action.recruit.usa-truck-supply`.
  [`called`](../crates/tgclient/src/actions/press.rs) names them.
- The object display's units, and the organizations in an HQ's places, by their ids, such
  as `object.unit.13402`. What's queued, or on its
  way to a place, has no id yet, so goes by its template, such as
  `object.queued.usa-truck-supply`; [`named`](../crates/tgclient/src/object_display.rs) says how
  several of one are told apart.
- Special operations, formations and missions by their ids, such as
  `special_op.assembly-line`, `formation.regiment-column` and `mission.allies01-el-alamein`.

`ui` lists the names, with why each dimmed one is dimmed, which is what a playtester most wants
to know.

A button that does the same thing has the same name under our interface and the original, so
orders work the same under either. [`tools/same_names.py`](../tools/same_names.py)
plays the same screens under both and checks `ui` lists the same names, apart from the buttons
only one HUD has, each with why.

### `look`

`objects` lists everything on the map, fog or not, and it's a cheat. A playtester should know
only what a player would, which `look` says in one reply, a JSON object whose tool lists its
schema. For example, trimmed:

```json
{"time": 10.3, "paused": true, "kingdom": 13383,
 "camera": {"at": [52.0, 376.0], "zoom": 1.0},
 "resources": {"money": 500},
 "selected": [13392],
 "things": [
   {"section": "mine", "kind": "building", "template": "usa_corps", "id": 13392, "at": [52, 376]},
   {"section": "seen", "kind": "building", "template": "weurope_cityblock10x10_02", "id": 11383},
   {"section": "known", "kind": "building", "template": "ger_bunker", "id": 1475, "last_seen": 180.0}
 ]}
```

- **mine**: what the player has.
- **seen**: others' things in sight, as a click decides what can be selected.
- **known**: buildings the fog shows as they were last seen, with when.
- Each of the player's things says what orders it can be given, as selecting it would show,
  by what the orders take, such as `recruit` and its templates, with why any it can't be
  given now can't. An organization also says its formation.
- **special**: the side's special operations it can call in now, and why the rest can't be.
- **panels**: what a turn can `open`.
- **buttons**: `ui` for the screen as it stands, with why each dimmed one is dimmed.
- **tip**: what the tooltip of the button under the pointer says, such as what it costs.

`look` isn't a cheat, since it only says what the screen already shows. Asked for what's
hidden, which is a cheat, it adds what the fog hides, so a run's log can show what the model
didn't know.

### The driving interface

A script of commands only says text, which a driver has to scrape, telling one refusal from
another by its wording, and can only ask what's changed. So the game serves an interface of its
own:

- **Transport**: MCP on the game's stdin and stdout, or over HTTP on a port (`--mcp`), a tool for each request and
  for each order, and `turn`, in a match no other machine shares. Each request waits for the
  screen to settle before it's answered. `--mcp-tools` lists the tools without starting the
  game, for a client to read.
- **What it offers**: only what a player has. Pressing buttons and clicking the map, what the
  screen shows (`look` and `ui`), and pausing and playing on until real-time play drops them,
  with whether the match is over. Nothing skips the interface or sees through the fog, so a
  playtester can't cheat by mistake.
- **Cheats**: with `--dev`, it also takes requests for building a scenario, such as raising
  things anywhere for any side, seeing through the fog, playing as another side, deciding the
  match and saying what's stuck, for working on a feature or a bug. Without it, each is refused
  as a cheat, so a playtest that proves a map can be finished fairly runs without `--dev`.
- **Replies are data**: `look` is an object, and a refusal has a kind and the reason, such as
  `{"error": "dimmed", "why": "…"}` or `{"error": "out_of_sight", "thing": 13392}`, so neither
  a script nor the model reads wording to tell failures apart.
- **What was heard**: each reply carries in `heard` what the screen has said since the call
  before: the message log's lines, each with the id of what it's about, which clicking it in
  the log goes to, subtitles shown only in their panel, and objectives as they come and change.

[Driving the game](driving.md) says how to use it.

## 3. The model

```
turn → reply → model → turn → …
```

- **Where it runs**: in a Claude Code session, so a map can be played from any session here,
  with someone watching and steering it or with no one watching. The `/playtest` skill splits
  a run in three. [`tools/playtest/playtest.py`](../tools/playtest/playtest.py) `start` builds
  the session's code and starts the map paused, serving its MCP on a port; a
  [`playtester`](../.claude/agents/playtester.md) agent, whose own frontmatter attaches it to
  that port, plays the map through the game's tools; and `finish` ends the match and writes
  the report, and the session judges what it leaves. So the playtester can be a cheaper model
  than the judge, to see how well each plays a map from its notes. The game knows nothing of
  runs: it only keeps each turn where `--mcp-turns` says, and its frame times where `--perf`
  does. A run's model, findings, notes and report are the script's and the skill's.
- **Tools**: the playtester is allowed only the game's `turn`, since each tool costs schema to
  read and is one more to choose among. Orders are kinds of order in `turn`, not tools of
  their own. Each turn takes one `why`, for the run's log, and each order may take its own.
  Pure runs offer no cheats.
- **Notes**: besides the briefing and the screen, the model is given notes, so it plays well
  enough to reach the parts of a map worth testing. What the templates on the map are called,
  cost and are for, it reads from their buttons' tooltips, as a player does, which the game
  makes from the data. The rest are a game's, written by hand from this project's specs, such
  as [AA's](../tools/playtest/aa/notes.md): how the game is played, such as supply, what HQs do
  and how to take a city. A map's own, in a folder of its own such as
  `tools/playtest/aa/tutorial01/`, are what earlier runs of it noted, which `finish` adds
  from the playtester's answer.
- **Time**: to start with, the match is paused while the model thinks, and each turn plays it
  on until something needs the model. Pausing is a crutch, and the aim
  is to drop it and play in real time, as a person does (a later step).
- **Context**: each reply is whole rather than what's changed, so none depends on one the
  session has compacted away. Cutting what it costs can come later.
- **Limits**: the playtester gives up after so many turns or so much game time, as its
  instructions say, so a model that's lost can't spend without end.
- **Interface**: a run plays under ours or the original, and a map is played under both.

A run *passes* if the match ends with the player winning. Either way, it reports *findings*:
what a playtester would tell you, such as a press refused for no reason it could see, an order
not followed, or a mission waiting on something it never said. The model keeps these as it
plays, each by its turn, and gives them in its answer once the match is over; `finish` puts
each in the run's report with the turns of its moment and that turn's screenshot, for a person
to sort. They don't fail the run.

### Running one

In a session here, `/playtest tutorial01`, or `/playtest tutorial01 original haiku` for the
original interface with Haiku playing. A session in a worktree plays that worktree's code. With
no one watching:

```sh
claude -p "/playtest tutorial01" --model opus \
  --allowedTools mcp__game__turn Agent Read Write Edit "Bash(python3 tools/spec.py:*)" \
  "Bash(python3 tools/playtest/playtest.py:*)" --max-budget-usd 10
```

A run leaves a folder under its map's in the main checkout's `target/playtest/`, even from a
worktree, such as
`target/playtest/aa/tutorial01/`, which `start` names. One run plays at a time on a machine,
since the playtester attaches to a set port. The map's folder also has its
`history.md`, a row per run of how it went, kept out of the repository since every run adds to
it. The run's folder has:

- `report.md`, and the same as `report.json`: whether it passed, how the match ended, the
  objectives, the screenshots, how the game ran and the findings.
- `summary.md`: the judge's verdict on the objectives, the findings and how the playtester
  played.
- `perf.jsonl`: how long each frame and tick took, which the game's `--perf` keeps.
- `turns/`: the game's `--mcp-turns` folder, with `turns.jsonl`, a line per turn with what the
  model asked, its `why` among it, and what came back, and each turn's screenshot and plans.
- `answer.json`: the playtester's answer.
- Screenshots: the end's, and the debriefing a match that's over goes on to, which shows how
  its objectives came out. The report shows the turns' screenshots of the start, once it's
  faded in, of each finding and of whatever the model picked.
- `match.film`, the match as a film that `tgserver` can show.
- `game.log`, and for a run that didn't pass, a save.

`python3 -m unittest discover tools/playtest` tests what needs neither the game nor a model.

## Steps

Each step is one pull request, in this order. The first five are useful without a model.

1. **Replace `tools/play.py`**: it plays a map until the mission ends and takes requests, as a
   Python module and as JSON lines. It starts with what needs no new names: `select`, `move`
   (by right click), `click`, `press`, `wait` and `look` from the verbs there are. Playthrough
   files, `tools/playthroughs/` and the recorder go, with what `docs/driving.md` and the README
   say of them.
2. **Name the action grid's buttons** by what fills them, in `actions`, for both HUDs, with
   why each dimmed one is dimmed. Then `recruit`, `build`, `research`, `attack` and `order`.
3. **Name the other numbered buttons**: the object display's slots and queue, special
   operations and missions. Then the test that both HUDs list the same names.
4. **Add the `look` verb**, with *said* (subtitles, messages and objective changes).
5. **Serve the driving interface**, and move `tools/play.py` onto it, so it parses no console
   text.
6. **Add the model**: the MCP server and `/playtest` skill, tooltips in `look`, the notes,
   `report`, the run's report and its log. The first targets are AA's tutorials.
7. **Play a turn in one call**: `turn`, and the orders in the game, each also a tool of its
   own. The playtest server passes the game's tools on as they are, keeping only the run's
   own, and `tools/play.py` becomes a thin client for scripts; both drop their own orders,
   and the playtester's tools go down to the few above.
8. **Play on until something needs the player**, checked in the game each tick, with what
   stopped it in the reply, rather than waits a client polls.
9. **Reply whole**, as JSON, with all the screen shows each turn, and `turn` with no time to
   play as the playtester's look.
10. **Pictures each turn**: the game saves plans of the whole map and of what's
   around the camera, both north up under a grid in metres, into the run, and the reply names
   the files, so a model reads one only when it needs to find its way or see what's there.
11. **Play by what's to be done**: a turn's orders go to things in the words `look` lists for
   each, beside special operations, panels, the camera and scenes, and the reply leaves out
   the buttons.
12. **Play AA's campaign missions** one by one, from `allies01_el_alamein`, under both
   interfaces.
13. **Play in real time**, without pausing: the model leaves orders running and turns it can
   come back to, and takes the ones that can't wait quickly.
14. **Play without a session**, from a loop of our own on the API, for batches of runs or CI,
   where finer control of the context and cost pays for it.
15. **K2**, once its own screens (designing companies, building) have names. Most of this comes
   for free, since names come from the data.

Once a model can play a map through, the same runs can do more, such as watching how fast the
game runs with `--perf`, or playing a run's requests again to see whether a change alters how it
goes. Checking how the original interface looks against the original's screenshots is a job of
its own.
