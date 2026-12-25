#!/usr/bin/env python3
"""Starts and finishes a playtest run, around a playtester that plays the
match through the game's own MCP tools in between.

    tools/playtest/playtest.py start MAP [--game aa|k2] [--hud modern|original]
                                         [--seed N] [--model ID] [--judge ID]
    tools/playtest/playtest.py watch RUN [--every SECONDS]
    tools/playtest/playtest.py finish RUN [--answer FILE]
    tools/playtest/playtest.py report RUN

start builds this checkout's game, starts the map paused with no window on
the port the playtester agent attaches to, keeping its calls in the run's
folder, and answers with the folder and the notes to give the playtester.
watch says every so often how the run stands, until its match is over.
finish ends the match, keeping what's left to go over, and writes the run's
report from its calls and the playtester's answer, adding the answer's notes
to the map's. report writes a finished run's report again, with the verdict
its judge left. docs/playtesting.md says how a run goes and what it leaves.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent)]

import play  # noqa: E402
import timeline  # noqa: E402

# Runs, and each map's history of them, are kept in the main checkout, so a
# history goes on across worktrees and outlasts each, and out of its build
# output, so cleaning that doesn't delete them.
RUNS = play.main_checkout() / "playtests"
# A folder per game, with its notes, and in it a folder per map played,
# with the map's own notes.
GAMES = HERE
# The port the game serves its MCP on, which the playtester agent's
# frontmatter names, so one run at a time on a machine.
PORT = 4518
# The run being played, so the next start can say which to finish.
PLAYING = RUNS / "playing"
# Game seconds after which a survey's screenshot shows the match faded in.
FADED_IN = 5
# Real seconds the game is given to quit.
QUITTING = 10
# The report's page, which a run's report is written into, and where in it.
PAGE = HERE / "report.html"
REPORT_GOES = "/*REPORT*/null"
# Real seconds between the updates of a run being watched.
UPDATES = 300
# How many kinds of thing an update counts, the most numerous first, and how
# many characters of a text it quotes, since an update is cut if it's long.
COUNTED, QUOTED = 6, 80
# How many surveys before a finding, its own included, it keeps the calls
# from, for its moment.
MOMENT = 3


def start(map, game="aa", hud="modern", seed=1, model=None, judge=None):
    """Starts a run, answering with its folder and the notes for playing it."""
    try:
        play.Mcp(PORT)
    except play.Closed:
        pass
    else:
        playing = PLAYING.read_text().strip() if PLAYING.exists() else "its run"
        raise play.Failed(f"a game already answers on port {PORT}: finish {playing} first")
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
    pid = play.start(map, game, PORT, dir, seed=seed, hud=hud,
                     args=["--mcp-log", dir / "log", "--perf", dir / "perf.jsonl"])
    run = {"map": map, "game": game, "hud": hud, "seed": seed, "model": model,
           "judge": judge, "began": began, "pid": pid, "commit": on_main()}
    (dir / "run.json").write_text(json.dumps(run, indent=1))
    PLAYING.parent.mkdir(parents=True, exist_ok=True)
    PLAYING.write_text(f"{dir}\n")
    notes = [f for f in (GAMES / game / "notes.md", GAMES / game / map / "notes.md")
             if f.exists()]
    return {"run": str(dir), "notes": [str(f) for f in notes]}


def on_main():
    """The commit of main's this checkout is built on, which outlasts a
    branch's own, or None if it can't tell."""
    try:
        base = subprocess.run(
            ["git", "-C", play.ROOT, "merge-base", "HEAD", "origin/main"],
            capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return None
    return base[:7]


def watch(dir, every=UPDATES):
    """Says how a run stands every so often, until its match is over, its
    game has gone or it's been finished."""
    dir = Path(dir)
    pid = json.loads((dir / "run.json").read_text())["pid"]
    had = 0
    while True:
        time.sleep(every)
        if (dir / "report.json").exists():
            print("the run is finished", flush=True)
            return
        called = calls(dir)
        print(update(called, had), flush=True)
        had = len(called)
        ended = last_seen(dir)
        if ended["over"]:
            print(f"the match is over: {ended['outcome']}", flush=True)
            return
        if not running(pid, dir):
            print("the game has gone, with the match not over", flush=True)
            return


def update(called, had=0):
    """How a run stands by its last survey, and what's come of its calls
    since the last update, which had so many of them."""
    new = called[had:]
    if not new:
        return "no calls since the last update"
    looks = [s for _, s in sorted(surveyed(called).items())]
    if not looks:
        return f"{len(new)} calls, with no survey yet"
    seen = looks[-1]
    objectives = seen.get("debriefing", seen).get("objectives", [])
    mine = Counter(t["template"] for t in seen.get("things", []) if t["section"] == "mine")
    parts = [f"objectives {done(objectives)}",
             *(f"{o['standing']}: {o['text'][:QUOTED]}" for o in objectives
               if o["standing"] != "completed")]
    if "money" in seen.get("resources", {}):
        parts.append(f"money {seen['resources']['money']:.0f}")
    parts.append("has " + (", ".join(f"{n} {t}" for t, n in mine.most_common(COUNTED))
                           or "nothing"))
    heard = [h for s in surveyed(new).values() for h in s.get("heard", [])]
    went = Counter(timeline.WENT.get(h.get("kind")) for h in heard)
    parts.append(f"since the last update: {went['good']} good and {went['bad']} bad "
                 f"messages, {sum(refusals(c['answer']) for c in new)} refused")
    whys = [c["asked"]["why"] for c in new if (c["asked"] or {}).get("why")]
    if whys:
        parts.append(f"last command: {str(whys[-1])[:QUOTED]}")
    at = f"{seen['time']:.0f} s" if "time" in seen else "debriefing"
    return f"{at}, survey {seen['survey']}: " + "; ".join(parts)


def finish(dir, answer=None, games=GAMES):
    """Ends a run's match and writes its report, answering with the report."""
    dir = Path(dir)
    run = json.loads((dir / "run.json").read_text())
    # Read before the match ends, since a run can't be finished twice.
    answer = answered(answer or {})
    ended = end_match(dir, run, answer["gave_up"])
    report = written_up(dir, run, ended, answer)
    write(dir, report)
    history(dir.parent, report)
    for line in answer["notes"]:
        note(games / run["game"] / run["map"], run["map"], line)
    if PLAYING.exists() and PLAYING.read_text().strip() == str(dir):
        PLAYING.unlink()
    return report


def again(dir):
    """Writes a finished run's report again, from what it left and its
    judge's verdict."""
    dir = Path(dir)
    if not (dir / "report.json").exists():
        raise play.Failed(f"{dir} has no report: finish it first")
    if not calls(dir):
        raise play.Failed(f"{dir} kept none of its calls, so there's nothing to go by")
    report = json.loads((dir / "report.json").read_text())
    report.update(analysed(dir), pictures=pictures(dir))
    kept = dir / "judgement.json"
    if kept.exists():
        try:
            judgement = json.loads(kept.read_text())
        except ValueError as e:
            raise play.Failed(f"{kept}: {e}") from None
        report["judgement"] = judged(judgement, report)
    write(dir, report)
    return report


def judged(judgement, report):
    """The judge's verdict, or Failed saying what's wrong with it."""
    if not isinstance(judgement, dict):
        raise play.Failed("the judgement isn't an object")
    for key, about in (("findings", "finding"), ("lost", "lost")):
        for one in judgement.get(key) or []:
            n = one.get(about) if isinstance(one, dict) else None
            of = report["findings"] if key == "findings" else report["timeline"]["lost"]
            if not isinstance(n, int) or not 1 <= n <= len(of):
                raise play.Failed(f"the judgement's {key} has {json.dumps(one)}, whose "
                                  f"{about} isn't a number from 1 to {len(of)}")
    return judgement


def write(dir, report):
    """Writes a run's report, as data and as a page for a person."""
    (dir / "report.json").write_text(json.dumps(report, indent=1))
    # Nothing the game said can end the script the page keeps it in.
    data = json.dumps(report).replace("<", "\\u003c")
    (dir / "report.html").write_text(PAGE.read_text().replace(REPORT_GOES, data, 1))


def analysed(dir):
    """What the run's calls and frames say of how its time went."""
    perf = dir / "perf.jsonl"
    lines = perf.read_text().splitlines() if perf.exists() else []
    saved = {int(f.name.split("-")[0]): f.stat().st_mtime
             for f in (dir / "log").glob("*-screenshot.png")}
    return timeline.analysed(calls(dir), lines, saved)


def pictures(dir):
    """The pictures each survey kept, by its number and then by what of."""
    kept = {}
    for file in sorted((dir / "log").glob("*-*.png")):
        n, of = file.stem.split("-", 1)
        kept.setdefault(str(int(n)), {})[of] = f"log/{file.name}"
    return kept


def answered(answer):
    """The playtester's answer, as the playtester agent gives it, with
    every list there and each survey a number, or Failed saying what's wrong."""
    def listed(key, *fields):
        given = answer.get(key) or []
        if not isinstance(given, list):
            raise play.Failed(f"the answer's {key} isn't a list")
        if not fields:
            return [str(line) for line in given]
        kept = []
        for item in given:
            try:
                kept.append({**item, "survey": int(item["survey"]),
                             **{f: str(item[f]) for f in fields}})
            except (TypeError, KeyError, ValueError):
                raise play.Failed(f"the answer's {key} has {json.dumps(item)}, "
                                  f"not a survey and {' and '.join(fields)}") from None
        return kept
    gave_up = answer.get("gave_up")
    return {"findings": listed("findings", "finding"), "shots": listed("shots", "caption"),
            "notes": listed("notes"), "gave_up": str(gave_up) if gave_up else None}


def end_match(dir, run, gave_up=None):
    """Ends the match, keeping its film, the end's screenshot, the
    debriefing a match that's over goes on to and a save of one not won,
    then quits the game; answers with how it ended."""
    mcp, gone_by = None, None
    try:
        mcp = play.Mcp(PORT)
        # The match may have played on since the playtester last looked.
        mcp.ask("survey")
    except play.Failed as e:
        gone_by = e
    ended = last_seen(dir, gave_up)
    try:
        if mcp is None:
            raise gone_by
        keep(mcp, "record", dir / "match.film")
        keep(mcp, "screenshot", dir / "ended.png")
        if not ended["won"]:
            keep(mcp, "save", dir / "ended.RSG")
        if ended["over"]:
            try:
                play.debrief(mcp, dir / "debriefing.png")
            except play.Failed as e:
                ended["debriefing"] = str(e)
        mcp.ask("quit")
    except play.Failed as e:
        if not ended["over"] and mcp is None:
            ended["outcome"] = f"the game had ended: {e}"
        print(f"playtest: {e}", file=sys.stderr)
    gone(run["pid"], dir)
    return ended


def last_seen(dir, gave_up=None):
    """How the match stood as the run's last survey saw it."""
    asked = [c["answer"] or {} for c in calls(dir) if c["tool"] == "survey"]
    looks = [a["ok"] for a in asked if "ok" in a]
    seen = looks[-1] if looks else {}
    # A debriefing doesn't say the time.
    time = next((s["time"] for s in reversed(looks) if "time" in s), None)
    came = play.came_out(seen)
    if came:
        outcome, won = came
    elif asked and "ok" not in asked[-1]:
        outcome, won = "couldn't tell how the match ended: it had been left", False
    else:
        outcome, won = f"given up: {gave_up}" if gave_up else "given up", False
    return {"outcome": outcome, "won": won, "time": time, "over": bool(came),
            "objectives": seen.get("debriefing", seen).get("objectives", [])}


def keep(mcp, request, file):
    """Asks the game to keep something in a file, which a run does without."""
    try:
        mcp.ask(request, file=str(file))
    except play.Failed as e:
        print(f"playtest: {request}: {e}", file=sys.stderr)


def running(pid, dir):
    """Whether the run's game is running. A pid whose program isn't keeping
    this run's log is another's, taken once the game had gone."""
    ran = subprocess.run(["ps", "-p", str(pid), "-o", "command="],
                         capture_output=True, text=True).stdout
    return str(dir / "log") in ran


def gone(pid, dir):
    """Waits for the run's game to quit, ending it if it doesn't."""
    if not running(pid, dir):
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


def calls(dir):
    """The run's calls of the playtester's tools, as the game kept them, but
    for one it's still writing."""
    log = dir / "log" / "calls.jsonl"
    text = log.read_text(errors="replace") if log.exists() else ""
    lines = text[:text.rfind("\n") + 1].splitlines()
    return [json.loads(line) for line in lines if line.strip()]


def surveyed(called):
    """The surveys among a run's calls, by number, each what it saw."""
    seen = [(c["answer"] or {}).get("ok") for c in called if c["tool"] == "survey"]
    return {s["survey"]: s for s in seen if s}


def refusals(answer):
    """How much of what a call asked for was refused: the whole call, or a
    command's orders and the rest it asked for."""
    if not answer or "refused" in answer:
        return 1
    done = answer.get("ok")
    if not isinstance(done, dict):
        return 0
    parts = [*(done.get("orders") or []), *(done.get("explained") or [])]
    parts += [done[k] for k in ("special", "camera", "skip_scene")
              if isinstance(done.get(k), dict)]
    return sum("refused" in p for p in parts)


def screenshot(dir, n):
    """The screenshot a survey kept, relative to the run's folder, if it did."""
    shot = Path("log") / f"{n:03}-screenshot.png"
    return str(shot) if (dir / shot).exists() else None


def written_up(dir, run, ended, answer):
    """The run's report, from how it ended, its calls and the playtester's
    answer."""
    called = calls(dir)
    surveys = surveyed(called)
    time_of = lambda n: surveys.get(n, {}).get("time")
    findings = []
    for found in answer.get("findings", []):
        n = found["survey"]
        moment = [c for c in called if n - MOMENT < c["survey"] <= n]
        findings.append({"survey": n, "time": time_of(n), "finding": found["finding"],
                         "calls": moment, "screenshot": screenshot(dir, n)})
    shots = [{"survey": s["survey"], "time": time_of(s["survey"]),
              "caption": s["caption"], "file": screenshot(dir, s["survey"])}
             for s in answer.get("shots", [])]
    faded = [n for n, seen in sorted(surveys.items()) if seen.get("time", 0) >= FADED_IN]
    kept = [(screenshot(dir, faded[0]) if faded else None, "The start"),
            ("ended.png", "The end"), ("debriefing.png", "The debriefing")]
    return {**{k: run[k] for k in ("map", "game", "hud", "seed", "model", "judge")},
            **ended, "surveys": len(surveys),
            "failed_requests": sum(refusals(c["answer"]) for c in called),
            **analysed(dir), "pictures": pictures(dir),
            "minutes": round((time.time() - run["began"]) / 60, 1),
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

| Began | Runner | Interface | Outcome | Game time | Minutes | Surveys | Objectives | Findings | Run | Judge |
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
             f"{report['minutes']:g}", str(report["surveys"]), done(report["objectives"]),
             str(len(report["findings"])), report["run"], report.get("judge") or ""]
    return "| " + " | ".join(c.replace("|", "/") for c in cells) + " |"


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
    watching = asked.add_parser("watch", help="say every so often how a run stands")
    watching.add_argument("run", type=Path, help="the folder start answered with")
    watching.add_argument("--every", type=int, default=UPDATES, metavar="SECONDS")
    finishing = asked.add_parser("finish", help="end a run's match and write its report")
    finishing.add_argument("run", type=Path, help="the folder start answered with")
    finishing.add_argument("--answer", type=Path,
                           help="the playtester's answer, as JSON: findings, notes, "
                                "shots and why it gave up, as the playtester agent gives it")
    reporting = asked.add_parser("report", help="write a finished run's report again, "
                                                "with its judgement.json")
    reporting.add_argument("run", type=Path, help="the run's folder")
    args = parser.parse_args()
    try:
        if args.step == "start":
            print(json.dumps(start(args.map, args.game, args.hud, args.seed, args.model,
                                   args.judge)))
        elif args.step == "watch":
            watch(args.run, args.every)
        elif args.step == "report":
            again(args.run)
            print(args.run / "report.html")
        else:
            answer = json.loads(args.answer.read_text()) if args.answer else None
            finish(args.run, answer)
            print(args.run / "report.html")
    except play.Failed as e:
        sys.exit(f"playtest: {e}")


if __name__ == "__main__":
    main()
