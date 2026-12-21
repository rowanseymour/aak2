"""A playtest run: the game's own tools for playing, passed on as the game
serves them, and the run's, which are starting and ending it, its notes,
findings and screenshots, and what it leaves: a log of every call,
screenshots, and a report of how it went and what was found, with a line in
its map's history."""

import json
import shutil
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

import bench  # noqa: E402
import play  # noqa: E402



# Runs, and each map's history of them, are kept in the main checkout's
# build output, so a history goes on across worktrees and outlasts each.
RUNS = play.main_checkout() / "target" / "playtest"
# A folder per game, with its notes, and in it a folder per map played,
# with the map's own notes.
GAMES = HERE
# What a run allows unless told otherwise: game seconds, and tool calls.
GAME_TIME = 3600
TURNS = 400
# The game's tools a playtester plays with, passed on as the game serves them.
FORWARDED = ("turn",)
# Game seconds before the start's screenshot, once a match has faded in.
FADED_IN = 5
# How much of a call's answer report.md quotes.
ANSWER_SHOWN = 300
# How many calls before a finding it keeps, for its moment.
MOMENT = 3

THING = {"anyOf": [{"type": "integer"}, {"type": "string"}],
         "description": "a thing by its id, or one of yours by its template"}
PLACE = {"anyOf": [THING, {"type": "array", "items": {"type": "number"},
                           "minItems": 2, "maxItems": 2}],
         "description": "a thing, or a place as [x, y] in metres"}


def tool(description, required=(), **properties):
    """A tool's description and the JSON schema of what it takes."""
    return {"description": description,
            "inputSchema": {"type": "object", "properties": properties,
                            "required": list(required), "additionalProperties": False}}


# The run's own tools, beside the game's.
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
    "report": tool(
        "Writes down a finding, as a playtester would tell it: a press refused for no reason "
        "the screen gave, an order not followed, a mission waiting on something it never said. "
        "It goes into the run's report with this moment's look, calls and a screenshot, "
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


def forwarded(listed):
    """The game's tools a playtester is given, as an MCP client lists them:
    without the schema of their structured answers, since this server
    answers with their JSON as text alone."""
    tools = []
    for listed_tool in listed:
        if listed_tool["name"] in FORWARDED:
            tools.append({k: v for k, v in listed_tool.items() if k != "outputSchema"})
    return tools


def text(result):
    """A tool result's words."""
    return "\n".join(c.get("text", "") for c in result.get("content", []) if c.get("type") == "text")


class Run:
    """One playtest at a time: the match it plays, and what it leaves."""

    def __init__(self, runs=RUNS, opener=play.Match, games=GAMES, lister=play.tools):
        self.runs, self.opener, self.games = Path(runs), opener, Path(games)
        self.lister = lister
        self.listed = None
        self.match = None
        self.dir = None
        self.ended = None

    def tools(self):
        """The tools offered: the game's a playtester plays with, then the
        run's own."""
        if self.listed is None:
            self.listed = forwarded(self.lister())
        return [*self.listed, *({"name": name, **t} for name, t in TOOLS.items())]

    def call(self, name, args):
        """Calls a tool by name, answering with what it found, logged: the
        all as data."""
        args = dict(args or {})
        if name == "start":
            return self.start(**args)
        if name not in TOOLS and name not in FORWARDED:
            raise play.Failed(f"no tool {name!r}")
        if not self.match:
            raise play.Failed("no match: start one")
        if self.ended:
            raise play.Failed("the match is over: start another")
        self.turn += 1
        entry = {"turn": self.turn, "tool": name, "args": args}
        try:
            if self.turn > self.turns:
                return self._finish({"outcome": f"out of turns: {self.turns}", "won": False,
                                     "time": self.match.now()})
            if name in FORWARDED:
                return self._forward(name, args, entry)
            answer = getattr(self, f"_{name}")(**args)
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
            if not self.ended:
                try:
                    entry["time"] = self.match.now()
                    entry["record"] = self.match.record()
                except play.Failed:
                    pass
            self._log(entry)
            self.moment = [*self.moment, entry][-MOMENT:]
            if self.ended:
                self._close_log()

    def _forward(self, name, args, entry):
        """Calls a game's tool, answering with what it answered, and with
        how the run ended if it did."""
        result = self.match.mcp.call(name, args)
        answer = entry["answer"] = result.get("structuredContent")
        if result.get("isError"):
            raise play.Failed(text(result), (answer or {}).get("refused"))
        self._count_refusals(entry["answer"])
        answer = self._pictures(answer)
        if not (self.dir / "start.png").exists() and self.match.now() >= FADED_IN:
            self._shot("start.png", "The start", must=False)
        try:
            self.match.check()
        except play.Ended as e:
            entry["ended"] = e.how
            return {**answer, **self._finish(e.how)}
        return answer

    def _count_refusals(self, answer):
        """Counts what a turn had refused, its orders and the rest it asked
        for, among the requests that failed."""
        answer = answer or {}
        parts = [*(answer.get("orders") or []), *(answer.get("explained") or [])]
        parts += [answer[k] for k in ("special", "open", "camera", "skip_scene", "closed")
                  if isinstance(answer.get(k), dict)]
        self.failed += sum("refused" in p for p in parts)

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
        self.findings, self.shots, self.moment = [], [], []
        self.objectives, self.failed = [], 0
        self.ended, self.match = None, None
        self.logged = open(self.dir / "log.jsonl", "w")
        self._log({"start": self.args})
        # How long each frame and tick took, for how the game ran.
        self.match = self.opener(map, game=game, hud=hud, seed=seed, limit=limit,
                                 args=["--perf", str(self.dir / "perf.jsonl")])
        notes = [f.read_text() for f in (self.games / game / "notes.md", self.map_dir / "notes.md")
                 if f.exists()]
        return self._pictures({"run": str(self.dir), "notes": "".join(notes) or "No notes yet.",
                               "look": self.match.look()})

    def _pictures(self, answer):
        """`answer` with pictures saved now, for the playtester to read or
        leave: plans of the whole map and of what's around where the camera
        looks, each with its colour key and where its grid falls. Also what the screen
        said while they were taken. A picture the game couldn't take is
        left out."""
        pictures = {}
        (self.dir / "turns").mkdir(exist_ok=True)
        for name in ("minimap", "overhead"):
            file = self.dir / "turns" / f"{self.turn:03}-{name}.png"
            try:
                result = self.match.mcp.call(name, {"file": str(file)})
            except play.Failed:
                continue
            got = result.get("structuredContent") or {}
            answer.setdefault("heard", []).extend(got.get("heard", []))
            if not result.get("isError") and file.exists():
                pictures[name] = {**(got.get("ok") or {}), "file": str(file)}
        return {**answer, "pictures": pictures}

    def _seen(self):
        """What the player sees now, as data."""
        seen = self.match.look()
        self.objectives = seen.get("objectives", self.objectives)
        return seen

    def _report(self, finding, at=None):
        seen = self._seen()
        n = len(self.findings) + 1
        shot = self._shot(f"finding-{n}.png", finding, at, must=False)
        self.findings.append({"turn": self.turn, "time": seen["time"], "finding": finding,
                              "calls": list(self.moment), "look": seen, "screenshot": shot})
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
                    seen = self.match.look()
                    found = [t for t in seen["things"] if t["id"] == at
                             or (t["mine"] and t["template"] == at)]
                    if not found:
                        raise play.Failed(f"the player knows of no {at}")
                    at = found[0]["at"]
                back = self.match.look()["camera"]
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
            self._seen()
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
    lines += [f"{report['failed_requests']} of the playtester's requests and orders failed.", ""]
    if report["perf"]:
        lines += ["## How the game ran", "", "```", report["perf"], "```", ""]
    lines += ["## Findings", ""]
    if not report["findings"]:
        lines.append("No findings.")
    for n, found in enumerate(report["findings"], 1):
        lines += [f"### {n}. At {found['time']:.0f} game seconds", "", found["finding"], ""]
        if found.get("screenshot"):
            lines += [f"![Finding {n}]({found['screenshot']})", ""]
        for call in found["calls"]:
            how = call.get("error") or json.dumps(call.get("answer"))
            # report.json keeps a long answer, such as a look, whole.
            how = how if len(how) <= ANSWER_SHOWN else how[:ANSWER_SHOWN] + "…"
            lines += [f"- {call['tool']} {json.dumps(call['args'])}:", "", "  ```",
                      *(f"  {line}" for line in how.splitlines()), "  ```"]
        lines.append("")
    return "\n".join(lines)
