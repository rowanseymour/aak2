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
   telling it the notes' files to read. Wait for it to finish. It answers with JSON: its
   findings, shots and notes, and why it gave up if it did.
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
- **How the game ran**: the report's `perf`, the frame and tick times the game kept. Go by
  the ticks: the match is paused while the playtester thinks and has no window, so its frame
  times say little.
- **Shots**: copy any screenshot good enough for the README, whether or not the playtester
  picked it, to the `shots` folder `docs/playtesting.md` describes: something happening, well
  framed, with no "Paused" or panel over it. Most runs have none or a few.
- **Notes**: tidy the lines the run added to the map's `notes.md`. Cut any that are wrong, repeat another or work round a fault, which is a finding.
  Take the *Guide* mark off a point the run bore out, and correct or cut one it showed wrong,
  unless the game is what's wrong.

Write that up as `summary.md` in the run's folder, with the debriefing's screenshot. Then say
in the conversation whether the run passed, which objectives were completed, the findings
you'd keep in a line each, how the playtester did and how the game ran, and give the run's
folder. Show the debriefing's screenshot, and those of the findings you kept, sent as files if
you can.
