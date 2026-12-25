# Playtesting with a model

How a model playtests a map as a person would: reading what the screen tells them,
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
script that looks before it acts. Both play through the same few tools of the game's.

## 1. Playing

A person playing looks, gives a few orders, and watches what comes of them. The game's tools
for a playtester are the parts of that, and the playtester makes the loop of them:

1. `survey` the match, pausing it: what the screen shows, and what it has said since the last
   survey.
2. Think, and give a `command`: a list of orders, with whatever else is to be done. It plays the
   match on before pressing anything.
3. Wait a while, outside the game.

```
survey(pause=true) → what the screen shows, what was said, the match paused
command(orders=[...], special=..., why="...") → which orders were accepted, the match playing
press(button="panel.messages") → pressed, or why it can't be
speed(speed=4) → the speed it plays at
```

The pause is only for thinking. A person presses buttons while the match plays, and missions
count on it: [one listening for a press](spec/triggers.toml) misses it when the press that starts the
listening is made in the same pause.

No call holds the match or waits for it, so nothing stops play for the playtester: an attack
that comes during a wait is seen at the next survey, as a player looking elsewhere would
miss it. Shorter waits see more. `speed` makes a long one, such as a march, take less real time.

A command is given in what's to be done, never in what's pressed: buttons, clicks and keys are the
game's business, and its orders press them. Orders go to the player's things, in the words
each thing's `orders` in a [survey](#a-survey) list; beside them, a command can call in a special
operation, point the camera, skip a scene and ask what an order would cost. For
example:

```json
{"orders": [{"things": [3868, 5717], "do": "move", "at": [150, 128]},
            {"things": [1220], "do": "recruit", "what": "rus-truck-ammo"},
            {"things": [3868], "do": "formation", "what": "regiment-column"}],
 "special": {"op": "rus-supply-drop-tutorial", "at": 2146}}
```

A button a command has no words for, such as a panel's, takes a `press`, by an id the notes give.
A panel left open covers the map, so a command's clicks are refused until it's closed.

### Orders

Each order makes the presses a person would make, each an ordinary request of the game's
[driving interface](#the-driving-interface) through the same queue, and reads only what a
survey gives, never the sim. So an order can't do anything a player couldn't, and meets the same
refusals. Some look between their steps, such as for the panel a press opens.

| Asked | Presses |
|---|---|
| `do: select` | a left click on the first thing, a shift-click on the rest |
| `do: move`, `at` | select them, a right click on the target |
| `do` an action, such as `kill` or `unpack`, `at` if it takes one | select them, press `action.<action>`, a left click on the target if it takes one |
| `do: recruit`, `what`, `at` if it's delivered | select the building, press `action.recruit` (or `action.recruit-location`), press its entry for `what`, a place if it's delivered |
| `do: build`, `what`, `at` | select the builder, press `action.construct`, press `action.construct.<template>`, a left click on the site |
| `do: research`, `what` | select the building, press `action.research`, press `action.research.<technology>` |
| `do: formation`, `what` | select them, press `formation.picker` where the formations are behind it, press `formation.<formation>` |
| `special`: `op`, `at` | press `special_op.<op>`, a left click on the target |
| `explain`: orders or special operations | select what an order's for and open its menu, hover over its button, answering with its tooltip, such as what it costs |

A target is a thing, a place, or a place beside a thing, since models place things by what's
there far better than by coordinates. A click names the thing or ground it lands on rather
than where it's drawn, so it reaches anywhere on the map; one on a thing out of sight is
refused. That leaves picking and hit-testing to tests of the interface itself.

Orders run in turn and don't hang on each other: a refused one doesn't stop the rest. Each
result is ok, with what it found, such as the ids it selected, or refused at the first press
that couldn't be made, with its kind and why, such as a button that isn't there or is dimmed.
That press is part of the test, so an order never falls back to a verb that skips the
interface. An order is accepted once its last press or click is taken, and none plays the match
on to see what comes of it. A buy that's short of money
is refused, saying by how much. The next surveys show the rest: things setting off, a site laid,
or a recruit out, with its id.

Of the requests orders are made of, only `press` is a tool of its own, which scripts also get
through the menus with.

### What comes back

Replies are JSON, each standing on its own. For example, cut down, a command's and then a
survey's:

```json
{"orders": [{"do": "move", "ok": [13399]},
            {"do": "recruit", "refused": {"error": "dimmed", "why": "Need 150"}}]}
```

```json
{"time": 28.1, "paused": true, "speed": 1.0,
 "things": [{"section": "mine", "template": "usa_rifle", "id": 13402,
             "at": [44, 152], "units": 5, "health": 0.62, "moving": false}],
 "heard": [{"event": "objective", "at": 22.5, "name": "take_bunker", "standing": "active"}]}
```

- With `--mcp-log`, a survey adds `pictures`: the files a screenshot, and plans of the whole
  map (`minimap`) and of what's around the camera (`overhead`), were saved to with it,
  in the folder it names, for the model to read or leave. The plans are north up under a grid
  in the metres orders take, in flat colours, showing only what the survey lists and what else
  stands in the way, with their colour keys and the ids they drew beside the files. They're for finding the way and seeing
  what's there; ids and places to give orders still come from the things listed.
- What the map places has the same id in every run, and what's made in play is known by the id
  a survey gives it, in the message that it's out or among the player's things.

### Who talks to it

A model or a script plays through the game's own tools (section 3). Neither has orders of its
own, so a new order in the game reaches both with no change to either.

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
  `object.queued.usa-truck-supply`; [`named`](../crates/tgclient/src/object_display/names.rs) says how
  several of one are told apart.
- Special operations, formations and missions by their ids, such as
  `special_op.assembly-line`, `formation.regiment-column` and `mission.allies01-el-alamein`.

`ui` lists the names, with why each dimmed one is dimmed, which is what a playtester most wants
to know.

A button that does the same thing has the same name under our interface and the original, so
orders work the same under either: a name both interfaces use is defined once, in the module
they share for what the button's about, such as
[`special_ops`](../crates/tgclient/src/special_ops.rs).

### A survey

A playtester should know only what a player would, which a `survey` says. For example, trimmed:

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
  given now can't. It also says how it stands, as the object display would with it selected,
  such as what it's doing and whether it's out of supply. An organization also says its formation.
- **special**: the side's special operations it can call in now, and why the rest can't be.
- **outcome**: how the match came out for each side, once it's over.

- **heard**: what the screen has said since the last survey: the message log's lines, each with
  the id of what it's about, which clicking it in the log goes to, subtitles shown only in their
  panel, and objectives as they come and change.

A survey isn't a cheat, since it only says what the screen already shows.

### The driving interface

A script of commands only says text, which a driver has to scrape, telling one refusal from
another by its wording, and can only ask what's changed. So the game serves an interface of its
own:

- **Transport**: MCP on the game's stdin and stdout, or over HTTP on a port (`--mcp`), in a
  match no other machine shares. Over HTTP, the playtester's tools are also served alone, at a
  path of their own. Each request waits for the
  screen to settle before it's answered. `--mcp-tools` lists the tools without starting the
  game, for a client to read.
- **What it offers**: only what a player has. Pressing buttons and clicking the map, what the
  screen shows, pausing and setting the speed, with how the match came out once it's over. Nothing skips the interface or sees through the fog, so a playtester
  can't cheat by mistake.
- **Cheats**: with `--dev`, it also takes requests for building a scenario, such as raising
  things anywhere for any side, for working on a feature or a bug. Without it, each is refused
  as a cheat, so a playtest that proves a map can be finished fairly runs without `--dev`.
- **Replies are data**: a survey is an object, and a refusal has a kind and the reason, such as
  `{"error": "dimmed", "why": "…"}` or `{"error": "out_of_sight", "thing": 13392}`, so neither
  a script nor the model reads wording to tell failures apart.

[Driving the game](driving.md) says how to use it.

## 3. The model

```
survey, pausing → model → command → wait → survey, pausing → …
```

- **Where it runs**: in a Claude Code session, so a map can be played from any session here,
  with someone watching and steering it or with no one watching. The `/playtest` skill splits
  a run in three. [`tools/playtest/playtest.py`](../tools/playtest/playtest.py) `start` builds
  the session's code and starts the map paused, serving its MCP on a port; a
  [`playtester`](../.claude/agents/playtester.md) agent, whose own frontmatter attaches it to
  that port, plays the map through the game's tools; and `finish` ends the match and writes
  the report, and the session judges what it leaves. So the playtester can be a cheaper model
  than the judge, to see how well each plays a map from its notes. The game knows nothing of
  runs: it only keeps the calls made where `--mcp-log` says, and its frame times where `--perf`
  does. A run's model, findings, notes and report are the script's and the skill's.
- **Tools**: the playtester is served only the few tools it plays with, since each tool costs
  schema to read and is one more to choose among. Orders are kinds of order in `command`, not tools of
  their own. Each command takes one `why`, for the run's log, and each order may take its own.
  Pure runs offer no cheats.
- **Notes**: besides the briefing and the screen, the model is given notes, so it plays well
  enough to reach the parts of a map worth testing. What the templates on the map are called,
  cost and are for, it reads from their buttons' tooltips, as a player does, which the game
  makes from the data. The rest are a game's, written by hand from this project's specs, such
  as [AA's](../tools/playtest/aa/notes.md): how the game is played, such as supply, what HQs do
  and how to take a city. A map's own, in a folder of its own such as
  `tools/playtest/aa/tutorial01/`, are what earlier runs of it noted, which `finish` adds
  from the playtester's answer. A map no run has played may start with points marked *Guide*,
  summed up from [a player's guide to the original](https://www.cheatbook.de/wfiles/axisandalliesb.htm),
  which judging a run unmarks, corrects or cuts.
- **Time**: the match plays in real time, and the model pauses it to think. Pausing is a crutch,
  and the aim is to drop it, as a person does without.
- **Context**: each reply is whole rather than what's changed, so none depends on one the
  session has compacted away. Cutting what it costs can come later.
- **Limits**: the playtester gives up after so many surveys or so much game time, as its
  instructions say, so a model that's lost can't spend without end.
- **Interface**: a run plays under ours or the original, and a map is played under both.

A run *passes* if the match ends with the player winning. Either way, it reports *findings*:
what a playtester would tell you, such as a press refused for no reason it could see, an order
not followed, or a mission waiting on something it never said. The model keeps these as it
plays, each by its survey, and gives them in its answer once the match is over; `finish` puts
each in the run's report with the calls of its moment and that survey's screenshot, for a person
to sort. They don't fail the run.

### Running one

In a session here, `/playtest tutorial01`, or `/playtest tutorial01 original haiku` for the
original interface with Haiku playing. A session in a worktree plays that worktree's code. With
no one watching:

```sh
claude -p "/playtest tutorial01" --model opus \
  --allowedTools mcp__game Agent "Bash(sleep:*)" Read Write Edit "Bash(python3 tools/spec.py:*)" \
  "Bash(python3 tools/playtest/playtest.py:*)" --max-budget-usd 10
```

A run leaves a folder under its map's in the main checkout's `playtests/`, even from a
worktree, such as
`playtests/aa/tutorial01/`, which `start` names. One run plays at a time on a machine,
since the playtester attaches to a set port. The map's folder also has its
`history.md`, a row per run of how it went, kept out of the repository since every run adds to
it. Screenshots from any run that would do for the README gather in `playtests/shots/`,
named for where they're from, such as `aa-tutorial01-modern-20261222-200820-023.png`, for a person
to pick from. The run's folder has:

- `report.html`, a page to open in a browser, and the same as `report.json`: whether it passed,
  the objectives, a timeline, where time was lost, how the game ran, the findings and every
  survey's screenshot, with the judge's verdict once there is one.
  [`timeline.py`](../tools/playtest/timeline.py) works out the times.
- `judgement.json`: the judge's verdict on the objectives, the findings, the time lost and how
  the playtester played. `playtest.py report` writes the report again with it, or for an
  older run that kept its `log/`.
- `perf.jsonl`: how long each frame and tick took, which the game's `--perf` keeps.
- `log/`: the playtester's calls and each survey's pictures, as the game's `--mcp-log` keeps
  them, which [its playtest module](../crates/tgclient/src/drive/playtest.rs) describes.
- `run.json`, how `start` started it, and `answer.json`, the playtester's answer, which
  `finish` reads.
- Screenshots: the end's, and the debriefing a match that's over goes on to, which shows how
  its objectives came out.
- `match.film`, the match as a film that `tgserver` can show.
- `game.log`, and for a run that didn't pass, a save.

How each campaign mission has come out is kept in the repository, by
[`progress.py`](../tools/playtest/progress.py), and shown in [development progress](progress.md)
with a screenshot of each mission, once a person has picked one from `playtests/shots/`.

`python3 -m unittest discover tools/playtest` tests what needs neither the game nor a model.

## Next

- **Play AA's campaign missions** one by one, from `allies01_el_alamein`, under both
  interfaces.
- **Play without pausing**: the model leaves orders running that it can come back to, and
  deals quickly with what can't wait.
- **Play without a session**, from a loop of our own on the API, for batches of runs or CI,
  where finer control of the context and cost pays for it.
- **K2**, once its own screens (designing companies, building) have names. Most of this comes
  for free, since names come from the data.

Once a model can play a map through, the same runs can do more, such as watching how fast the
game runs with `--perf`, or playing a run's requests again to see whether a change alters how it
goes. Checking how the original interface looks against the original's screenshots is a job of
its own.
