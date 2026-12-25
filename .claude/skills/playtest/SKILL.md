---
name: playtest
description: Playtests a map of AA or K2 as a person would. This skill starts the game, a playtester agent plays it through the game's own MCP, then this skill judges the run from what it leaves: whether the objectives were really completed, which findings are the game's fault, how the game ran and how well the playtester played. Triggers on "/playtest MAP [modern|original] [haiku|sonnet|opus|fable]" or a request to playtest a map.
---

# Playtest

A run has two parts. The `playtester` agent plays the map, and you judge what it leaves. Its
model can be a cheaper one than yours, to see how well it plays, so judge from the run's files,
not from what the playtester says it did.

`docs/playtesting.md` says what a run is for and what it leaves.

## Playing

Pick the playtester's model: the one named, else `sonnet`.

1. Start the game, giving the interface named, ours (`modern`) unless another was, and the
   playtester's and your own full model ids:

   ```sh
   python3 tools/playtest/playtest.py start MAP --hud modern --model claude-sonnet-5-6 --judge claude-opus-5-5
   ```

   It answers with the run's folder and the notes to give the playtester.
2. Start the `playtester` agent with the Agent tool, giving `model` the model picked, and
   telling it the notes' files to read. It answers with JSON: its findings, shots and notes,
   and why it gave up if it did.

   While it plays, run `python3 -u tools/playtest/playtest.py watch RUN` under the Monitor
   tool, with its longest timeout, starting it again if it expires before the run ends. For
   each update it gives, tell the user in a few lines how the match stands and what's changed
   since the last, in plain words rather than the data's names.
3. Write that JSON to `answer.json` in the run's folder, and finish the run, which ends the
   match, writes the report and adds the notes to the map's:

   ```sh
   python3 tools/playtest/playtest.py finish RUN --answer RUN/answer.json
   ```

   If the playtester gave no JSON, finish it with an `answer.json` you write from what it said.
   Finish every run you start, even one that went wrong: the next can't start until you do.

## Judging

Read the run's `report.json` and look at its screenshots. Then:

- **Objectives**: whether each was completed, by the debriefing's screenshot, which a match
  that's over ends on, and the report's objectives, which should agree. Say where they
  don't. With no debriefing, the match didn't end: say how it did.
- **Findings**: for each, whether it's the game's fault or the playtester's own mistake, from
  its moment's calls. Check a rule it hangs on in `docs/spec` with
  `tools/spec.py find`.
- **The playtester**: how well it played, from `log/calls.jsonl`, each call as asked and answered: surveys taken, the requests that
  failed and why, whether it waited too long to see what needed it, time spent stuck or going round in circles, and objectives it could have
  completed but didn't.
- **Where time was lost**: the report's `timeline.lost` lists the longest pauses, where the game
  fell behind, quiet stretches played slowly, orders refused over and over and stretches with no
  objective moving on. Say why for those that matter, from the calls and screenshots of their
  surveys: the game, the map, the playtester or the machine.
- **How the game ran**: the report's `perf`: the average frame rate, the dips, when each came
  and what held it up, and the ticks. Go by the ticks more than the frames, since a run has no
  window. Dips held up by a different part each time, or by nothing in the ticks, look like the
  machine's stalls rather than the game's.
- **Shots**: copy any screenshot good enough for the README, whether or not the playtester
  picked it, to the `shots` folder `docs/playtesting.md` describes: something happening, well
  framed, with no "Paused" or panel over it. Most runs have none or a few.
- **Notes**: tidy the lines the run added to the map's `notes.md`. Cut any that are wrong, repeat another or work round a fault, which is a finding.
  Take the *Guide* mark off a point the run bore out, and correct or cut one it showed wrong,
  unless the game is what's wrong.

Write that up as `judgement.json` in the run's folder, in plain text, leaving out what there's
nothing to say on. `finding` and `lost` count from 1 in the report's lists, and a `verdict` is
a word or two, such as "Game's fault", "Playtester's mistake", "Tools" or "Not proven":

```json
{"summary": "...", "objectives": "...", "playtester": "...", "game": "...",
 "findings": [{"finding": 1, "verdict": "Game's fault", "why": "..."}],
 "lost": [{"lost": 2, "why": "..."}]}
```

Then put it in the report:

```sh
python3 tools/playtest/playtest.py report RUN
```

For one of AA's campaign missions or tutorials, record how it came out, which updates the README
and `docs/progress.md`:

```sh
python3 tools/playtest/progress.py record RUN won|played|blocked [--by ISSUE...]
```

- `won`: the debriefing shows the mission won.
- `blocked`: a finding that's the game's fault stops anyone winning, with the issues it's tracked
  in. With no issue for it yet, say so and ask before opening one. A run that fell short of what
  blocked an earlier one is `blocked` too, while that issue is open.
- `played`: anything else, such as a playtester that gave up, ran out of time or lost.
  Never call its own mistakes `blocked`.

Don't record a run that was only a check, or that failed for the tools' or the machine's sake.

Then say in the conversation whether the run passed, which objectives were completed, the
findings you'd keep in a line each, where time was lost, how the playtester did and how the game
ran, with its average frame rate and worst dips, and link to the run's `report.html` by its full
path. Don't publish it as an artifact. Show the debriefing's screenshot, and those of the
findings you kept, sent as files if you can.
