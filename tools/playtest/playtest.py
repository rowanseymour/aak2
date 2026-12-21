#!/usr/bin/env python3
"""Starts and finishes a playtest run, around a playtester that plays the
match through the game's own MCP tools in between.

    tools/playtest/playtest.py start MAP [--game aa|k2] [--hud modern|original]
                                         [--seed N] [--model ID] [--judge ID]
    tools/playtest/playtest.py finish RUN [--answer FILE]

start builds this checkout's game, starts the map paused with no window on
the port the playtester agent attaches to, keeping each turn in the run's
folder, and answers with the folder and the notes to give the playtester.
finish ends the match, keeping what's left to go over, and writes the run's
report from its turns and the playtester's answer, adding the answer's notes
to the map's. docs/playtesting.md says how a run goes and what it leaves.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import bench  # noqa: E402
import play  # noqa: E402

# Runs, and each map's history of them, are kept in the main checkout's
# build output, so a history goes on across worktrees and outlasts each.
RUNS = play.main_checkout() / "target" / "playtest"
# A folder per game, with its notes, and in it a folder per map played,
# with the map's own notes.
GAMES = HERE
# The port the game serves its MCP on, which the playtester agent's
# frontmatter names, so one run at a time on a machine.
PORT = 4518
# The run being played, so the next start can say which to finish.
PLAYING = RUNS / "playing"
# Game seconds after which a turn's screenshot shows the match faded in.
FADED_IN = 5
# Real seconds the game is given to start serving its MCP.
STARTING = 180
# Real seconds the game is given to quit.
QUITTING = 10
# How much of a call's answer report.md quotes.
ANSWER_SHOWN = 300
# How many turns before a finding, its own included, it keeps, for its moment.
MOMENT = 3


def start(map, game="aa", hud="modern", seed=1, model=None, judge=None):
    """Starts a run, answering with its folder and the notes for playing it."""
    try:
        play.Attached(PORT)
    except play.Closed:
        pass
    else:
        playing = PLAYING.read_text().strip() if PLAYING.exists() else "its run"
        raise play.Failed(f"a game already answers on port {PORT}: finish {playing} first")
    data = os.environ.get(f"{game.upper()}_INSTALL")
    if not data:
        raise play.Failed(f"no game folder: set {game.upper()}_INSTALL")
    program = play.build(game)
    began = time.time()
    stamp = time.strftime("%Y%m%d-%H%M%S", time.localtime(began))
    played = RUNS / game / map
    dir = played / f"{hud}-{stamp}"
    # Another run begun the same second takes the next name.
    for n in range(2, 100):
        try:
            dir.mkdir(parents=True)
            break
        except FileExistsError:
            dir = played / f"{hud}-{stamp}-{n}"
    (dir / "options.toml").write_text(f"hud = {json.dumps(hud)}\n")
    with open(dir / "game.log", "w") as log:
        game_run = subprocess.Popen(
            [program, os.path.expanduser(data), map, "--seed", str(seed), "--headless",
             "--mcp", str(PORT), "--mcp-turns", dir / "turns", "--perf", dir / "perf.jsonl",
             "--options", dir / "options.toml"],
            cwd=play.ROOT, stdin=subprocess.DEVNULL, stdout=log, stderr=log,
            start_new_session=True)
    try:
        mcp = attach(game_run)
        play.until_in_match(mcp, game_run)
        mcp.ask("pause", paused=True)
        kingdom = mcp.ask("look")["kingdom"]
    except BaseException:
        game_run.kill()
        raise
    run = {"map": map, "game": game, "hud": hud, "seed": seed, "model": model,
           "judge": judge, "began": began, "pid": game_run.pid, "kingdom": kingdom}
    (dir / "run.json").write_text(json.dumps(run, indent=1))
    PLAYING.parent.mkdir(parents=True, exist_ok=True)
    PLAYING.write_text(f"{dir}\n")
    notes = [f for f in (GAMES / game / "notes.md", GAMES / game / map / "notes.md")
             if f.exists()]
    return {"run": str(dir), "notes": [str(f) for f in notes]}


def attach(game_run):
    """The game's MCP, once it serves it."""
    until = time.monotonic() + STARTING
    while True:
        try:
            return play.Attached(PORT)
        except play.Closed:
            if game_run.poll() is not None:
                raise play.Failed(f"the game ended before serving its MCP ({game_run.returncode})")
            if time.monotonic() > until:
                raise play.Failed(f"the game didn't serve its MCP in {STARTING}s")
            time.sleep(0.5)


def finish(dir, answer=None, games=GAMES):
    """Ends a run's match and writes its report, answering with the report."""
    dir = Path(dir)
    run = json.loads((dir / "run.json").read_text())
    # Read before the match ends, since a run can't be finished twice.
    answer = answered(answer or {})
    ended = end_match(dir, run, answer["gave_up"])
    report = written_up(dir, run, ended, answer)
    (dir / "report.json").write_text(json.dumps(report, indent=1))
    (dir / "report.md").write_text(written(report))
    history(dir.parent, report)
    for line in answer["notes"]:
        note(games / run["game"] / run["map"], run["map"], line)
    if PLAYING.exists() and PLAYING.read_text().strip() == str(dir):
        PLAYING.unlink()
    return report


def answered(answer):
    """The playtester's answer, as the playtester agent gives it, with
    every list there and each turn a number, or Failed saying what's wrong."""
    def listed(key, *fields):
        given = answer.get(key) or []
        if not isinstance(given, list):
            raise play.Failed(f"the answer's {key} isn't a list")
        if not fields:
            return [str(line) for line in given]
        kept = []
        for item in given:
            try:
                kept.append({**item, "turn": int(item["turn"]),
                             **{f: str(item[f]) for f in fields}})
            except (TypeError, KeyError, ValueError):
                raise play.Failed(f"the answer's {key} has {json.dumps(item)}, "
                                  f"not a turn and {' and '.join(fields)}") from None
        return kept
    gave_up = answer.get("gave_up")
    return {"findings": listed("findings", "finding"), "shots": listed("shots", "caption"),
            "notes": listed("notes"), "gave_up": str(gave_up) if gave_up else None}


def end_match(dir, run, gave_up=None):
    """Ends the match, keeping its film, the end's screenshot, the
    debriefing a match that's over goes on to and a save of one not won,
    then quits the game; answers with how it ended."""
    ended = {"outcome": "the game had ended", "won": False, "time": None, "over": False,
             "objectives": []}
    mcp = None
    try:
        mcp = play.Attached(PORT)
        outcome, seen = mcp.ask("outcome"), mcp.ask("look")
        said = ", ".join(f'"{k["name"]}" ({k["id"]}) {k["outcome"]}' for k in outcome["kingdoms"])
        over = outcome["over"]
        won = over and any(k["id"] == run["kingdom"] and k["outcome"] == "won"
                           for k in outcome["kingdoms"])
        given_up = f"given up: {gave_up}" if gave_up else "given up"
        ended = {"outcome": f"match over: {said}" if over else given_up, "won": won,
                 "time": seen["time"], "over": over, "objectives": seen.get("objectives", [])}
        keep(mcp, "record", dir / "match.film")
        keep(mcp, "screenshot", dir / "ended.png")
        if not won:
            keep(mcp, "save", dir / "ended.RSG")
        if over:
            try:
                play.debrief(mcp, dir / "debriefing.png")
            except play.Failed as e:
                ended["debriefing"] = str(e)
    except play.Closed as e:
        ended["outcome"] = f"the game had ended: {e}"
        mcp = None
    except play.Failed as e:
        ended["outcome"] = f"couldn't tell how the match ended: {e}"
    if mcp:
        try:
            mcp.ask("quit")
        except play.Failed:
            pass
    gone(run["pid"], dir)
    return ended


def keep(mcp, request, file):
    """Asks the game to keep something in a file, which a run does without."""
    try:
        mcp.ask(request, file=str(file))
    except play.Failed as e:
        print(f"playtest: {request}: {e}", file=sys.stderr)


def gone(pid, dir):
    """Waits for the run's game to quit, ending it if it doesn't. A pid
    whose program isn't keeping this run's turns is another's, taken once
    the game had gone."""
    ran = subprocess.run(["ps", "-p", str(pid), "-o", "command="],
                         capture_output=True, text=True).stdout
    if str(dir / "turns") not in ran:
        return
    until = time.monotonic() + QUITTING
    while time.monotonic() < until:
        try:
            os.kill(pid, 0)
        except OSError:
            return
        time.sleep(0.2)
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass


def turns(dir):
    """The run's turns, as the game kept them, by number."""
    log = dir / "turns" / "turns.jsonl"
    lines = log.read_text().splitlines() if log.exists() else []
    return {t["turn"]: t for t in map(json.loads, filter(str.strip, lines))}


def refusals(answer):
    """How many of what a turn asked for were refused: the whole turn, or
    its orders and the rest it asked for."""
    if not answer or "refused" in answer:
        return 1
    parts = [*(answer.get("orders") or []), *(answer.get("explained") or [])]
    parts += [answer[k] for k in ("special", "open", "camera", "skip_scene", "closed")
              if isinstance(answer.get(k), dict)]
    return sum("refused" in p for p in parts)


def time_of(turn):
    """The game time a turn ended at, if it says."""
    look = ((turn or {}).get("answer") or {}).get("look") or {}
    return look.get("time")


def screenshot(dir, n):
    """The screenshot a turn kept, relative to the run's folder, if it did."""
    shot = Path("turns") / f"{n:03}-screenshot.png"
    return str(shot) if (dir / shot).exists() else None


def written_up(dir, run, ended, answer):
    """The run's report, from how it ended, its turns and the playtester's
    answer."""
    played = turns(dir)
    findings = []
    for found in answer.get("findings", []):
        n = found["turn"]
        moment = [played[t] for t in range(n - MOMENT + 1, n + 1) if t in played]
        findings.append({"turn": n, "time": time_of(played.get(n)), "finding": found["finding"],
                         "turns": moment, "screenshot": screenshot(dir, n)})
    shots = [{"turn": s["turn"], "time": time_of(played.get(s["turn"])),
              "caption": s["caption"], "file": screenshot(dir, s["turn"])}
             for s in answer.get("shots", [])]
    faded = [n for n, t in sorted(played.items()) if (time_of(t) or 0) >= FADED_IN]
    kept = [(screenshot(dir, faded[0]) if faded else None, "The start"),
            ("ended.png", "The end"), ("debriefing.png", "The debriefing")]
    perf = dir / "perf.jsonl"
    ran = bench.summary(perf.read_text().splitlines(), float("inf")) if perf.exists() else ""
    return {**{k: run[k] for k in ("map", "game", "hud", "seed", "model", "judge")},
            **ended, "turns_used": len(played),
            "failed_requests": sum(refusals(t.get("answer")) for t in played.values()),
            "perf": ran, "minutes": round((time.time() - run["began"]) / 60, 1),
            "began": time.strftime("%Y-%m-%d %H:%M", time.localtime(run["began"])),
            "run": dir.name,
            "screenshots": [{"file": f, "caption": c} for f, c in kept
                            if f and (dir / f).exists()],
            "shots": shots, "findings": findings}


def note(map_dir, map, line):
    """Adds a line to a map's notes, which every later playtest of it is given."""
    map_dir.mkdir(parents=True, exist_ok=True)
    notes = map_dir / "notes.md"
    if not notes.exists():
        notes.write_text(f"# Playing {map}\n\n")
    with open(notes, "a") as f:
        f.write(f"- {line.strip()}\n")


HISTORY = """# History

A row per playtest of this map, which the run adds as it ends.

| Began | Runner | Interface | Outcome | Game time | Minutes | Turns | Objectives | Findings | Run | Judge |
|---|---|---|---|---|---|---|---|---|---|---|
"""


def history(played, report):
    """Adds the run to its map's history, which stays with the runs rather
    than in the repository, since every run adds to it."""
    kept = played / "history.md"
    if not kept.exists():
        kept.write_text(HISTORY)
    else:
        # A history begun with fewer columns takes the new ones, which come
        # after the old.
        had, header = kept.read_text().splitlines(), HISTORY.splitlines()
        if had[:len(header)] != header:
            rows = [line for line in had if line.startswith("| ") and "---" not in line][1:]
            kept.write_text(HISTORY + "".join(row + "\n" for row in rows))
    with open(kept, "a") as f:
        f.write(history_row(report) + "\n")


def done(objectives):
    """How many objectives were completed, of how many."""
    return f"{sum(o['standing'] == 'completed' for o in objectives)}/{len(objectives)}"


def history_row(report):
    """A run's row in its map's history."""
    outcome = "won" if report["won"] else report["outcome"].split(":")[0]
    at = f"{report['time']:.0f} s" if report.get("time") is not None else ""
    cells = [report["began"], report.get("model") or "unknown", report["hud"], outcome, at,
             f"{report['minutes']:g}", str(report["turns_used"]), done(report["objectives"]),
             str(len(report["findings"])), report["run"], report.get("judge") or ""]
    return "| " + " | ".join(c.replace("|", "/") for c in cells) + " |"


def written(report):
    """A run's report, for a person to read and sort its findings."""
    passed = "passed" if report["won"] else "didn't pass"
    at = f" at {report['time']:.0f} game seconds" if report.get("time") is not None else ""
    by = f" by {report['model']}" if report.get("model") else ""
    if report.get("judge"):
        by += f", judged by {report['judge']}"
    lines = [f"# {report['map']} under the {report['hud']} interface",
             "", f"{passed.capitalize()}: {report['outcome']}{at}, "
                 f"in {report['turns_used']} turns and {report['minutes']:g} minutes{by}.", ""]
    shots = [f"![{s['caption']}]({s['file']})" for s in report["screenshots"]]
    if shots:
        lines += [" ".join(shots), ""]
    if report.get("debriefing"):
        lines += [f"No debriefing: {report['debriefing']}", ""]
    if report["objectives"]:
        lines += [f"## Objectives: {done(report['objectives'])} completed", ""]
        lines += [f"- {o['standing']}: {o['text']}" for o in report["objectives"]]
        lines.append("")
    if report["shots"]:
        lines += ["## Screenshots", ""]
        for shot in report["shots"]:
            when = f"At turn {shot['turn']}"
            if shot["time"] is not None:
                when += f", {shot['time']:.0f} game seconds"
            lines += [f"{when}: {shot['caption']}", ""]
            if shot["file"]:
                lines += [f"![{shot['caption']}]({shot['file']})", ""]
    lines += [f"{report['failed_requests']} of the playtester's requests and orders failed.", ""]
    if report["perf"]:
        lines += ["## How the game ran", "", "```", report["perf"], "```", ""]
    lines += ["## Findings", ""]
    if not report["findings"]:
        lines.append("No findings.")
    for n, found in enumerate(report["findings"], 1):
        when = f"At turn {found['turn']}"
        if found["time"] is not None:
            when += f", {found['time']:.0f} game seconds"
        lines += [f"### {n}. {when}", "", found["finding"], ""]
        if found.get("screenshot"):
            lines += [f"![Finding {n}]({found['screenshot']})", ""]
        for turn in found["turns"]:
            how = json.dumps(turn.get("answer"))
            # report.json keeps a long answer, such as a look, whole.
            how = how if len(how) <= ANSWER_SHOWN else how[:ANSWER_SHOWN] + "…"
            lines += [f"- turn {turn['turn']} {json.dumps(turn['asked'])}:", "", "  ```",
                      *(f"  {line}" for line in how.splitlines()), "  ```"]
        lines.append("")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    asked = parser.add_subparsers(dest="step", required=True)
    starting = asked.add_parser("start", help="start a map for a playtester to play")
    starting.add_argument("map")
    starting.add_argument("--game", default="aa", choices=["aa", "k2"])
    starting.add_argument("--hud", default="modern", choices=["modern", "original"],
                          help="the interface: this project's own, or the original's")
    starting.add_argument("--seed", type=int, default=1)
    starting.add_argument("--model", help="the model playing, for the map's history")
    starting.add_argument("--judge", help="the model judging the run, for the map's history")
    finishing = asked.add_parser("finish", help="end a run's match and write its report")
    finishing.add_argument("run", type=Path, help="the folder start answered with")
    finishing.add_argument("--answer", type=Path,
                           help="the playtester's answer, as JSON: findings, notes, "
                                "shots and why it gave up, as the playtester agent gives it")
    args = parser.parse_args()
    try:
        if args.step == "start":
            print(json.dumps(start(args.map, args.game, args.hud, args.seed, args.model,
                                   args.judge)))
        else:
            answer = json.loads(args.answer.read_text()) if args.answer else None
            finish(args.run, answer)
            print(args.run / "report.md")
    except play.Failed as e:
        sys.exit(f"playtest: {e}")


if __name__ == "__main__":
    main()
