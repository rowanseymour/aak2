"""A playtest run: the tools a model plays a map with, which are
tools/play.py's requests, plus report for findings, and what the run leaves:
a log of every call, screenshots, and a report of how it went and what was
found, with a line in its map's history."""

import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

import bench  # noqa: E402
import play  # noqa: E402



def main_checkout():
    """The repository's main checkout, which a worktree shares its git
    folder with, or this one's if it can't tell."""
    try:
        common = subprocess.run(
            ["git", "-C", ROOT, "rev-parse", "--path-format=absolute", "--git-common-dir"],
            capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return ROOT
    return Path(common).parent


# Runs, and each map's history of them, are kept in the main checkout's
# build output, so a history goes on across worktrees and outlasts each.
RUNS = main_checkout() / "target" / "playtest"
# A folder per game, with its notes, and in it a folder per map played,
# with the map's own notes.
GAMES = HERE
# What a run allows unless told otherwise: game seconds, and tool calls.
GAME_TIME = 3600
TURNS = 400
# Requests that only read the screen, whose replies the log leaves out of
# what a call sent, since they're large and the call's own look has them.
READS = {"look", "ui", "outcome"}
# Game seconds before the start's screenshot, once a match has faded in.
FADED_IN = 5
# How much of a request's answer report.md quotes.
ANSWER_SHOWN = 200

THING = {"anyOf": [{"type": "integer"}, {"type": "string"}],
         "description": "a thing by its id, or one of yours by its template"}
PLACE = {"anyOf": [THING, {"type": "array", "items": {"type": "number"},
                           "minItems": 2, "maxItems": 2}],
         "description": "a thing, or a place as [x, y] in metres"}
THINGS = {"type": "array", "items": THING, "minItems": 1}
WHY = {"type": "string", "description": "what you mean this to do, for the run's log"}


def tool(description, required=(), **properties):
    """A tool's description and the JSON schema of what it takes."""
    properties = {**properties, "why": WHY}
    return {"description": description,
            "inputSchema": {"type": "object", "properties": properties,
                            "required": list(required), "additionalProperties": False}}


TOOLS = {
    "start": tool(
        "Starts a map, paused, with no cheats, and answers with the notes on how the game is "
        "played and the first look. One match at a time.",
        ["map"],
        map={"type": "string", "description": "the map, such as tutorial01"},
        game={"type": "string", "enum": ["aa", "k2"], "default": "aa"},
        hud={"type": "string", "enum": ["modern", "original"], "default": "modern",
             "description": "the interface: this project's own, or the original's"},
        seed={"type": "integer", "default": 1},
        limit={"type": "number", "default": GAME_TIME,
               "description": "game seconds before the run ends unwon"},
        turns={"type": "integer", "default": TURNS,
               "description": "tool calls before the run ends unwon"},
        model={"type": "string",
               "description": "the model playing, such as claude-haiku-5-5, for the map's history"},
        judge={"type": "string",
               "description": "the model that judges the run afterwards, if another one does"},
    ),
    "look": tool(
        "What the player can see. After the first, things that haven't changed since the last "
        "look are left out, and those no longer seen are listed in gone; full gives them all.",
        full={"type": "boolean", "default": False},
    ),
    "select": tool("Clicks the first thing and shift-clicks the rest.", ["things"],
                   things=THINGS),
    "move": tool("Selects things and right-clicks a place or thing.", ["things", "to"],
                 things=THINGS, to=PLACE),
    "attack": tool("Selects things, presses Attack and clicks a place or thing.",
                   ["things", "target"], things=THINGS, target=PLACE),
    "order": tool(
        "Selects things and presses an order's action button by its command, such as guard "
        "(the button action.guard), then clicks a target if given and the button waits for one.",
        ["action", "things"], action={"type": "string"}, things=THINGS, target=PLACE),
    "recruit": tool(
        "Has a building recruit a template from its Deploy menu, or deliver one to a place "
        "(Deploy to Location). Answers once it's paid for; a later look shows it out.",
        ["template", "building"], template={"type": "string"}, building=THING, at=PLACE),
    "build": tool("Has a builder put up a template at a place.",
                  ["template", "builder", "at"], template={"type": "string"},
                  builder=THING, at=PLACE),
    "research": tool("Has a building research a technology from its Research menu.",
                     ["technology", "building"], technology={"type": "string"},
                     building=THING),
    "hover": tool(
        "Holds the pointer over a button, by its id, and answers with its tooltip, such as "
        "its name, what it costs and what it's for, or null if it shows none.", ["button"],
        button={"type": "string"}),
    "press": tool("Presses a button on screen by its id, as look lists it.", ["button"],
                  button={"type": "string"},
                  mouse={"type": "string", "enum": ["left", "right"], "default": "left"}),
    "click": tool(
        "Clicks the map at a place or thing, or the minimap where it draws one, which moves "
        "the view there, or gives the order being aimed there. While aiming something, such "
        "as where to unpack, it fails if the click isn't taken.", ["at"], at=PLACE,
        button={"type": "string", "enum": ["left", "right"], "default": "left"},
        held={"type": "string", "enum": ["shift", "ctrl", "alt"]},
        on={"type": "string", "enum": ["map", "minimap"], "default": "map"}),
    "key": tool("Presses a key as a hotkey file writes it, such as esc or ctrl-s.", ["chord"],
                chord={"type": "string"}),
    "wait": tool(
        "Plays the match on, which is paused otherwise, for game seconds, or until what's named "
        "comes about within seconds (%g if not given): \"end\", \"objective NAME "
        "active|completed|failed\", \"exists THING\", \"gone THING\" or \"still THING\", "
        "such as \"objective objective_2 completed\" or \"exists 4097\". Answers with a look, "
        "early once the screen says something new, such as a message or an objective, with woke "
        "saying so, unless said is false." % play.WAIT_LIMIT,
        seconds={"type": "number"}, until={"type": "string"},
        said={"type": "boolean", "default": True,
              "description": "answer early once the screen says something new"}),
    "report": tool(
        "Writes down a finding, as a playtester would tell it: a press refused for no reason "
        "the screen gave, an order not followed, a mission waiting on something it never said. "
        "It goes into the run's report with this moment's look, requests and a screenshot, "
        "taken with the camera at a place or thing if given; it doesn't end the run.",
        ["finding"], finding={"type": "string"}, at=PLACE),
    "screenshot": tool(
        "Keeps a screenshot for the run's report, with a caption saying what it shows, taken "
        "with the camera at a place or thing if given. The start, each finding and the end "
        "get one without asking.", ["caption"], caption={"type": "string"}, at=PLACE),
    "note": tool(
        "Adds a line to the map's notes, which every later playtest of it is given at start: "
        "what would help the next playtester play it, such as what a mission wants and where. "
        "A finding goes in report instead.", ["line"], line={"type": "string"}),
    "end": tool("Gives the run up, ending the match, and answers with the run's report."),
}


def rounded(value):
    """A reply with its numbers to a tenth, for reading and comparing."""
    if isinstance(value, float):
        return round(value, 1)
    if isinstance(value, list):
        return [rounded(v) for v in value]
    if isinstance(value, dict):
        return {k: rounded(v) for k, v in value.items()}
    return value


def shown(seen):
    """A look as the model's given it: rounded, without what play.py adds
    for its own use."""
    seen = rounded(seen)
    # A button that's neither dimmed nor chosen is its id alone.
    seen["buttons"] = [b["id"] if b.keys() == {"id"} else b for b in seen.get("buttons", [])]
    for thing in seen["things"]:
        for key in ("mine", "x", "y"):
            thing.pop(key, None)
    return seen


def changes(seen, before):
    """A look with only the things that differ from those of the look
    before, by id, and the ids of those it no longer lists."""
    now = {t["id"]: t for t in seen["things"]}
    changed = [t for id, t in now.items() if before.get(id) != t]
    gone = sorted(set(before) - set(now))
    return {**seen, "things": changed, "gone": gone, "unchanged": len(now) - len(changed)}


class Run:
    """One playtest at a time: the match it plays, and what it leaves."""

    def __init__(self, runs=RUNS, opener=play.Match, games=GAMES):
        self.runs, self.opener, self.games = Path(runs), opener, Path(games)
        self.match = None
        self.dir = None
        self.ended = None

    def call(self, name, args):
        """Calls a tool by name, answering with what it found, logged."""
        if name not in TOOLS:
            raise play.Failed(f"no tool {name!r}")
        args = dict(args or {})
        why = args.pop("why", None)
        if name == "start":
            return self.start(**args)
        if not self.match:
            raise play.Failed("no match: start one")
        if self.ended:
            raise play.Failed("the match is over: start another")
        self.turn += 1
        entry = {"turn": self.turn, "tool": name, "args": args}
        if why:
            entry["why"] = why
        self.sent = []
        try:
            if self.turn > self.turns:
                return self._finish({"outcome": f"out of turns: {self.turns}", "won": False,
                              "time": self.match.now()})
            answer = getattr(self, f"_{name}", None)
            answer = answer(**args) if answer else getattr(self.match, name)(**args)
            entry["answer"] = answer
            return answer
        except play.Ended as e:
            entry["ended"] = e.how
            return self._finish(e.how)
        except play.Closed as e:
            return self._finish({"outcome": str(e), "won": False, "time": None})
        except play.Failed as e:
            self.failed += 1
            entry["error"] = str(e)
            if e.refused:
                entry["refused"] = e.refused
            raise
        finally:
            entry["sent"], self.sent = self.sent, []
            if not self.ended:
                try:
                    entry["time"] = self.match.now()
                    entry["record"] = self.match.record()
                except play.Failed:
                    pass
            self._log(entry)
            if name != "look":
                self.since_look.append(entry)
            if self.ended:
                self._close_log()

    def start(self, map, game="aa", hud="modern", seed=1, limit=GAME_TIME, turns=TURNS,
              model=None, judge=None):
        if self.match and not self.ended:
            raise play.Failed("a match is being played: end it first")
        self.began = time.time()
        stamp = time.strftime("%Y%m%d-%H%M%S", time.localtime(self.began))
        # A map's runs, and its history, have a folder of their own.
        self.played = self.runs / game / map
        self.dir = self.played / f"{hud}-{stamp}"
        # Another run begun the same second takes the next name.
        for n in range(2, 100):
            try:
                self.dir.mkdir(parents=True)
                break
            except FileExistsError:
                self.dir = self.played / f"{hud}-{stamp}-{n}"
        self.map_dir = self.games / game / map
        self.args = {"map": map, "game": game, "hud": hud, "seed": seed,
                     "limit": limit, "turns": turns, "model": model, "judge": judge}
        self.turn, self.turns = 0, turns
        self.findings, self.shots, self.since_look, self.last = [], [], [], {}
        self.objectives, self.failed = [], 0
        self.ended, self.sent, self.match = None, [], None
        self.logged = open(self.dir / "log.jsonl", "w")
        self._log({"start": self.args})
        # How long each frame and tick took, for how the game ran.
        self.match = self.opener(map, game=game, hud=hud, seed=seed, limit=limit,
                                 args=["--perf", str(self.dir / "perf.jsonl")])
        self._listen(self.match.mcp)
        notes = [f.read_text() for f in (self.games / game / "notes.md", self.map_dir / "notes.md")
                 if f.exists()]
        return {"run": str(self.dir), "notes": "\n".join(notes) or None,
                "look": self._look(full=True)}

    def _listen(self, mcp):
        """Keeps each request a call sends the game, with what came back."""
        ask = mcp.ask

        def asked(request, **fields):
            sent = {"request": request, **fields}
            try:
                got = ask(request, **fields)
            except play.Failed as e:
                self.sent.append({"sent": sent, "refused": e.refused or str(e)})
                raise
            self.sent.append({"sent": sent} if request in READS else {"sent": sent, "got": got})
            return got
        mcp.ask = asked

    def _look(self, full=False):
        seen = shown(self.match.look())
        self.objectives = seen.get("objectives", self.objectives)
        before, self.last = self.last, {t["id"]: t for t in seen["things"]}
        self.since_look = []
        return seen if full or not before else changes(seen, before)

    def _wait(self, seconds=None, until=None, said=True):
        self.match.wait(seconds=seconds, until=until, said=said)
        if not (self.dir / "start.png").exists() and self.match.now() >= FADED_IN:
            self._shot("start.png", "The start", must=False)
        seen = self._look()
        if getattr(self.match, "woken", False):
            seen["woke"] = "said" if until is None else f"said, before {until}"
        return seen

    def _report(self, finding, at=None):
        seen = shown(self.match._seen())
        n = len(self.findings) + 1
        shot = self._shot(f"finding-{n}.png", finding, at, must=False)
        self.findings.append({"turn": self.turn, "time": seen["time"], "finding": finding,
                              "requests": list(self.since_look), "look": seen,
                              "screenshot": shot})
        return f"noted, finding {n}"

    def _screenshot(self, caption, at=None):
        shot = self._shot(f"shot-{len(self.shots) + 1}.png", caption, at)
        if not shot:
            raise play.Failed("the game took no screenshot")
        self.shots.append({"turn": self.turn, "time": self.match.now(), "caption": caption,
                           "file": shot})
        return shot

    def _shot(self, name, caption, at=None, must=True):
        """Takes a screenshot into the run's folder, with the camera at a
        place or thing if given, put back after; answers with its file's
        name, or None if the game took none. One that isn't a must, taken
        alongside something else, never fails what it goes with."""
        back = None
        try:
            if at is not None:
                if not isinstance(at, (list, tuple)):
                    found = self.match._things(at)
                    if not found:
                        raise play.Failed(f"the player knows of no {at}")
                    at = found[0]["at"]
                back = self.match._seen()["camera"]
                self.match.camera(at=at)
            self.match.screenshot(self.dir / name)
        except play.Closed:
            return None
        except play.Failed:
            if must:
                raise
        finally:
            if back:
                try:
                    self.match.camera(at=back["at"], zoom=back["zoom"])
                except play.Failed:
                    pass
        return name if (self.dir / name).exists() else None

    def _note(self, line):
        self.map_dir.mkdir(parents=True, exist_ok=True)
        notes = self.map_dir / "notes.md"
        if not notes.exists():
            notes.write_text(f"# Playing {self.args['map']}\n\n")
        with open(notes, "a") as f:
            f.write(f"- {line.strip()}\n")
        return f"noted in {notes}"

    def _end(self):
        return self._finish({"outcome": "given up", "won": False, "time": self.match.now()})

    def _finish(self, how):
        """Ends the match, keeping its film, and writes the run's report."""
        self.ended = how
        try:
            self.match.record(file=self.dir / "match.film")
            self.objectives = self.match._seen().get("objectives", self.objectives)
        except play.Failed:
            pass
        if how.get("over"):
            # Closing leaves a match not won as it's shown then, which would
            # be the debriefing, so it's kept before that.
            self._shot("ended.png", "The end", must=False)
            if not how["won"]:
                try:
                    self.match.mcp.ask("save", file=str(self.dir / "ended.RSG"))
                except play.Failed:
                    pass
            try:
                self.match.debriefing(self.dir / "debriefing.png")
            except play.Failed as e:
                self._log({"debriefing": str(e)})
        self.match.close(leave=not how["won"])
        # What the game left to look into a loss with goes with the run.
        scratch = Path(self.match.scratch)
        if scratch.exists():
            for left in scratch.iterdir():
                if not (self.dir / left.name).exists():
                    shutil.move(str(left), self.dir / left.name)
            shutil.rmtree(scratch, ignore_errors=True)
        perf = self.dir / "perf.jsonl"
        ran = bench.summary(perf.read_text().splitlines(), float("inf")) if perf.exists() else ""
        report = {**self.args, **how, "turns_used": self.turn, "failed_requests": self.failed,
                  "perf": ran,
                  "minutes": round((time.time() - self.began) / 60, 1),
                  "began": time.strftime("%Y-%m-%d %H:%M", time.localtime(self.began)),
                  "run": self.dir.name, "objectives": self.objectives,
                  "screenshots": [s for s, _ in KEPT if (self.dir / s).exists()],
                  "shots": self.shots, "findings": self.findings}
        (self.dir / "report.json").write_text(json.dumps(report, indent=1))
        (self.dir / "report.md").write_text(written(report))
        self._history(report)
        return {"ended": how, "findings": len(self.findings), "run": str(self.dir)}

    def _history(self, report):
        """Adds the run to its map's history, which stays with the runs
        rather than in the repository, since every run adds to it."""
        history = self.played / "history.md"
        if not history.exists():
            history.write_text(HISTORY)
        else:
            # A history begun with fewer columns takes the new ones, which
            # come after the old.
            had, header = history.read_text().splitlines(), HISTORY.splitlines()
            if had[:len(header)] != header:
                rows = [line for line in had if line.startswith("| ") and "---" not in line][1:]
                history.write_text(HISTORY + "".join(row + "\n" for row in rows))
        with open(history, "a") as f:
            f.write(history_row(report) + "\n")

    def _close_log(self):
        self._log({"ended": self.ended})
        self.logged.close()

    def _log(self, entry):
        self.logged.write(json.dumps(entry) + "\n")
        self.logged.flush()

    def close(self):
        """Quits a match left playing, as when the model's session ends."""
        if self.match and not self.ended:
            self._finish({"outcome": "the playtester left", "won": False,
                          "time": None})
            self._close_log()


# The screenshots every run is meant to have, with their captions.
KEPT = [("start.png", "The start"), ("ended.png", "The end"),
        ("debriefing.png", "The debriefing")]

HISTORY = """# History

A row per playtest of this map, which the run adds as it ends.

| Began | Runner | Interface | Outcome | Game time | Minutes | Turns | Objectives | Findings | Run | Judge |
|---|---|---|---|---|---|---|---|---|---|---|
"""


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
    shots = [f"![{c}]({s})" for s, c in KEPT if s in report["screenshots"]]
    if shots:
        lines += [" ".join(shots), ""]
    if report["objectives"]:
        lines += [f"## Objectives: {done(report['objectives'])} completed", ""]
        lines += [f"- {o['standing']}: {o['text']}" for o in report["objectives"]]
        lines.append("")
    if report["shots"]:
        lines += ["## Screenshots", ""]
        for shot in report["shots"]:
            lines += [f"At {shot['time']:.0f} game seconds: {shot['caption']}", "",
                      f"![{shot['caption']}]({shot['file']})", ""]
    lines += [f"{report['failed_requests']} of the playtester's requests failed.", ""]
    if report["perf"]:
        lines += ["## How the game ran", "", "```", report["perf"], "```", ""]
    lines += ["## Findings", ""]
    if not report["findings"]:
        lines.append("No findings.")
    for n, found in enumerate(report["findings"], 1):
        lines += [f"### {n}. At {found['time']:.0f} game seconds", "", found["finding"], ""]
        if found.get("screenshot"):
            lines += [f"![Finding {n}]({found['screenshot']})", ""]
        for r in found["requests"]:
            how = r.get("error") or json.dumps(r.get("answer"))
            # report.json keeps a long answer, such as a look, whole.
            how = how if len(how) <= ANSWER_SHOWN else how[:ANSWER_SHOWN] + "…"
            lines.append(f"- {r['tool']} {json.dumps(r['args'])}: {how}")
        lines.append("")
    return "\n".join(lines)
