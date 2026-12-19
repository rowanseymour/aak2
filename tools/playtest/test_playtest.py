"""Tests for what a playtest does without a game or a model: the tools'
schemas, how looks are cut down, and what a run leaves.

    python3 -m unittest discover tools/playtest
"""

import inspect
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import server  # noqa: E402
from session import TOOLS, Run, changes, play, shown  # noqa: E402


def thing(id, at, mine=False, moving=False):
    return {"section": "mine" if mine else "seen", "kind": "organization",
            "template": "regiment_rus_infantry", "id": id, "kingdom": 1, "at": at,
            "health": 1.0, "moving": moving, "mine": mine, "x": at[0], "y": at[1]}


class Mcp:
    def __init__(self, match):
        self.match = match

    def ask(self, request, **fields):
        if request == "record":
            return {"steps": self.match.steps, "orders": 0, "hash": f"{self.match.steps:016x}"}
        if request == "press" and fields["button"] == "action.pack":
            raise play.Failed("dimmed", {"error": "dimmed", "why": "Cannot pack"})
        return None


class Match:
    """Stands in for play.Match: a match whose things are what it's given."""

    def __init__(self, map, **_):
        self.mcp = Mcp(self)
        self.scratch = tempfile.mkdtemp()
        self.time, self.steps, self.won = 0.0, 0, False
        self.things = [thing(1, [10.04, 20.0], mine=True), thing(2, [50.0, 50.0])]
        self.closed = None
        self.objectives = [{"name": "objective_1", "standing": "completed", "text": "Move"},
                           {"name": "objective_2", "standing": "active", "text": "Win"}]
        self.at, self.cameras = {"at": [0.0, 0.0], "zoom": 0.5}, []

    def look(self):
        return self._seen()

    def _seen(self):
        return {"time": self.time, "things": [dict(t) for t in self.things],
                "buttons": [], "said": [], "objectives": list(self.objectives),
                "camera": dict(self.at)}

    def _things(self, named):
        return [t for t in self._seen()["things"] if t["id"] == named]

    def camera(self, at=None, zoom=None, pitch=None):
        self.at["at"] = list(at)
        self.cameras.append(list(at))

    def screenshot(self, file):
        Path(file).write_bytes(b"png")

    def now(self):
        return self.time

    def record(self, file=None):
        if file:
            Path(file).write_bytes(b"film")
        return self.mcp.ask("record")

    def wait(self, seconds=None, until=None, said=False):
        self.time += seconds
        self.steps += int(seconds * 16)
        if self.won:
            raise play.Ended({"outcome": "match over", "won": True, "time": self.time,
                              "over": True})

    def debriefing(self, file):
        Path(file).write_bytes(b"png")

    def press(self, button, mouse="left"):
        self.mcp.ask("press", button=button, mouse=mouse)

    def select(self, things):
        self.mcp.ask("click", on={"object": things[0]})
        return things

    def close(self, leave=None):
        self.closed = leave


class Schemas(unittest.TestCase):
    def test_each_tool_takes_what_its_request_does(self):
        run = Run()
        for name, t in TOOLS.items():
            schema = t["inputSchema"]
            does = getattr(run, f"_{name}", None) or getattr(run if name == "start" else play.Match,
                                                            name)
            params = inspect.signature(does).parameters
            takes = {p for p in params if p != "self"}
            needs = {p for p, v in params.items()
                     if p != "self" and v.default is inspect.Parameter.empty}
            self.assertEqual(set(schema["properties"]) - {"why"}, takes, name)
            self.assertEqual(set(schema["required"]), needs, name)
            self.assertFalse(schema["additionalProperties"])
            json.dumps(t)

    def test_the_tools_are_the_requests_and_report(self):
        offered = set(TOOLS) - {"start", "end", "report", "screenshot", "note"}
        self.assertEqual(offered, play.REQUESTS - {"record"})


class Clicks(unittest.TestCase):
    def test_a_click_on_the_minimap_is_where_it_draws_a_place_or_thing(self):
        match = object.__new__(play.Match)
        asked = []
        match.mcp = type("Mcp", (), {"ask": lambda _, r, **f: asked.append((r, f))})()
        match._seen = lambda: {"things": [thing(2, [50.0, 60.0])], "selected": []}
        match.click([5, 6], on="minimap")
        match.click(2, button="right", held="shift", on="minimap")
        self.assertEqual(asked, [
            ("click", {"mouse": "left", "held": [], "on": {"minimap": [5, 6]}}),
            ("click", {"mouse": "right", "held": ["shift"], "on": {"minimap": [50.0, 60.0]}}),
        ])
        with self.assertRaises(play.Failed):
            match.click(3, on="minimap")
        with self.assertRaises(play.Failed):
            match.click([5, 6], on="sky")


class Looks(unittest.TestCase):
    def test_a_look_is_rounded_and_has_only_what_the_game_said(self):
        seen = shown({"time": 1.234, "things": [thing(1, [10.04, 20.06], mine=True)],
                      "buttons": [{"id": "panel.messages"},
                                  {"id": "action.pack", "dimmed": "Cannot pack"}]})
        self.assertEqual(seen["time"], 1.2)
        self.assertEqual(seen["buttons"],
                         ["panel.messages", {"id": "action.pack", "dimmed": "Cannot pack"}])
        self.assertEqual(seen["things"][0]["at"], [10.0, 20.1])
        self.assertNotIn("mine", seen["things"][0])

    def test_a_later_look_has_only_what_changed(self):
        before = {1: shown({"things": [thing(1, [1.0, 1.0])]})["things"][0],
                  2: shown({"things": [thing(2, [2.0, 2.0])]})["things"][0]}
        seen = shown({"things": [thing(1, [1.0, 1.0]), thing(3, [3.0, 3.0])]})
        later = changes(seen, before)
        self.assertEqual([t["id"] for t in later["things"]], [3])
        self.assertEqual(later["gone"], [2])
        self.assertEqual(later["unchanged"], 1)


class GameMcp:
    """Stands in for the game's MCP: advance plays time on, saying
    what's due by then, and a click takes or leaves what's being aimed."""

    def __init__(self, says=(), takes=True):
        self.time, self.says, self.takes = 0.0, list(says), takes
        self.aiming, self.heard = True, []

    def ask(self, request, **fields):
        if request == "outcome":
            return {"over": False, "kingdoms": []}
        if request == "advance":
            self.time += fields["seconds"]
            while self.says and self.says[0]["at"] <= self.time:
                self.heard.append(self.says.pop(0))
            return {"time": self.time}
        if request == "click":
            self.aiming = self.aiming and not self.takes
            return None
        if request == "look":
            return {"time": self.time, "things": [], "selected": [], "objectives": [],
                    "aiming": self.aiming,
                    "tip": {"title": "Left click where to unpack"} if self.aiming else None}
        raise AssertionError(request)


def played(mcp):
    match = object.__new__(play.Match)
    match.mcp, match.ended, match.limit, match.realtime = mcp, None, None, False
    match.dev, match.stood = False, {}
    return match


class Requests(unittest.TestCase):
    def test_a_wait_answers_early_once_something_is_said_if_asked(self):
        said = {"event": "message", "at": 3.0, "text": "Click a formation button"}
        self.assertGreaterEqual(played(GameMcp([dict(said)])).wait(seconds=10), 10)
        self.assertLess(played(GameMcp([dict(said)])).wait(seconds=10, said=True), 4)
        match = played(GameMcp([dict(said)]))
        self.assertLess(match.wait(until="objective objective_11 completed", seconds=300,
                                   said=True), 4)
        self.assertTrue(match.woken)
        match.wait(seconds=2, said=True)
        self.assertFalse(match.woken)

    def test_a_wait_until_runs_out_after_its_seconds(self):
        match = played(GameMcp())
        with self.assertRaisesRegex(play.Failed, "within 20 game seconds"):
            match.wait(until="objective objective_11 completed", seconds=20)
        self.assertLess(match.now(), 21)

    def test_a_click_while_aiming_fails_if_it_isnt_taken(self):
        with self.assertRaisesRegex(play.Failed, "wasn't taken.*where to unpack"):
            played(GameMcp(takes=False)).click([158, 110])
        played(GameMcp(takes=True)).click([150, 128])


class Runs(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.games = Path(tempfile.mkdtemp())
        self.run = Run(runs=self.dir, opener=Match, games=self.games)

    def logged(self):
        return [json.loads(line) for line in (self.run.dir / "log.jsonl").read_text().splitlines()]

    def test_a_run_logs_each_call_with_what_it_sent_and_the_hash(self):
        started = self.run.start("tutorial01")
        self.assertEqual(len(started["look"]["things"]), 2)
        self.run.call("select", {"things": [1], "why": "to see what it can do"})
        with self.assertRaises(play.Failed):
            self.run.call("press", {"button": "action.pack"})
        entries = self.logged()
        self.assertEqual(entries[0]["start"]["map"], "tutorial01")
        select, press = entries[1], entries[2]
        self.assertEqual(select["why"], "to see what it can do")
        self.assertEqual(select["sent"], [
            {"sent": {"request": "click", "on": {"object": 1}}, "got": None}])
        self.assertEqual(select["record"]["hash"], "0000000000000000")
        self.assertEqual(press["refused"], {"error": "dimmed", "why": "Cannot pack"})

    def test_a_wait_answers_with_what_changed(self):
        self.run.start("tutorial01")
        self.run.match.things[0] = thing(1, [12.0, 20.0], mine=True, moving=True)
        seen = self.run.call("wait", {"seconds": 5})
        self.assertEqual([t["id"] for t in seen["things"]], [1])
        self.assertEqual(seen["unchanged"], 1)

    def test_findings_keep_their_moment_and_go_into_the_report(self):
        self.run.start("tutorial01")
        self.run.call("look", {})
        self.run.call("select", {"things": [1]})
        self.run.call("report", {"finding": "the regiment's tooltip names no cost"})
        self.run.match.won = True
        ended = self.run.call("wait", {"seconds": 10})
        self.assertTrue(ended["ended"]["won"])
        self.assertIs(self.run.match.closed, False)
        report = json.loads((self.run.dir / "report.json").read_text())
        found, = report["findings"]
        self.assertEqual([r["tool"] for r in found["requests"]], ["select"])
        self.assertEqual(found["screenshot"], "finding-1.png")
        self.assertTrue((self.run.dir / "ended.png").exists())
        self.assertIn("![The debriefing](debriefing.png)",
                      (self.run.dir / "report.md").read_text())
        self.assertEqual(len(found["look"]["things"]), 2)
        self.assertIn("names no cost", (self.run.dir / "report.md").read_text())
        self.assertEqual(self.logged()[-1], {"ended": ended["ended"]})
        self.assertTrue((self.run.dir / "match.film").exists())
        with self.assertRaises(play.Failed):
            self.run.call("look", {})

    def test_a_run_ends_unwon_once_its_turns_are_used(self):
        self.run.start("tutorial01", turns=2)
        self.run.call("look", {})
        self.run.call("look", {})
        ended = self.run.call("look", {})
        self.assertEqual(ended["ended"]["outcome"], "out of turns: 2")
        self.assertFalse(ended["ended"]["won"])
        self.assertIs(self.run.match.closed, True)


    def test_screenshots_go_into_the_report_with_the_camera_put_back(self):
        self.run.start("tutorial01")
        self.run.call("wait", {"seconds": 2})
        self.assertFalse((self.run.dir / "start.png").exists())
        self.run.call("wait", {"seconds": 4})
        self.assertTrue((self.run.dir / "start.png").exists())
        self.run.call("screenshot", {"caption": "the enemy's bunker", "at": 2})
        self.assertEqual(self.run.match.cameras, [[50.0, 50.0], [0.0, 0.0]])
        self.assertTrue((self.run.dir / "shot-1.png").exists())
        self.run.call("end", {})
        written = (self.run.dir / "report.md").read_text()
        self.assertIn("![the enemy's bunker](shot-1.png)", written)
        self.assertIn("![The start](start.png)", written)
        self.assertIn("Objectives: 1/2 completed", written)

    def test_a_finding_whose_screenshot_fails_is_kept(self):
        self.run.start("tutorial01")
        self.run.call("report", {"finding": "odd", "at": 99})
        self.assertIsNone(self.run.findings[0]["screenshot"])
        with self.assertRaises(play.Failed):
            self.run.call("screenshot", {"caption": "nothing", "at": 99})

    def test_a_run_not_over_has_no_debriefing(self):
        self.run.start("tutorial01")
        self.run.call("end", {})
        self.assertFalse((self.run.dir / "debriefing.png").exists())

    def test_a_run_adds_to_its_maps_history_and_notes(self):
        self.run.start("tutorial01", model="claude-opus-5-5")
        self.run.call("note", {"line": "the Corps HQ is north of the start"})
        self.run.call("end", {})
        self.run.start("tutorial01")
        self.assertIn("north of the start", (self.games / "aa" / "tutorial01" / "notes.md").read_text())
        self.run.call("end", {})
        self.assertEqual(self.run.dir.parent, Path(self.dir) / "aa" / "tutorial01")
        rows = (self.run.dir.parent / "history.md").read_text().splitlines()
        first, second = rows[-2], rows[-1]
        self.assertIn("| claude-opus-5-5 | modern | given up |", first)
        self.assertIn("modern-", first)
        self.assertIn("| 1/2 | 0 |", first)
        self.assertIn("| unknown |", second)

    def test_a_history_with_fewer_columns_takes_the_new_ones(self):
        played = Path(self.dir) / "aa" / "tutorial01"
        played.mkdir(parents=True)
        old = "| 2026-12-18 | claude-opus-5-5 | modern | won | 1 s | 1 | 1 | 0/0 | 0 | run |"
        (played / "history.md").write_text(
            "# History\n\n| Began | Model |\n|---|---|\n" + old + "\n")
        self.run.start("tutorial01", judge="claude-opus-5-5")
        self.run.call("end", {})
        rows = (played / "history.md").read_text().splitlines()
        self.assertIn("| Judge |", rows[4])
        self.assertEqual(rows[6], old)
        self.assertTrue(rows[7].endswith("| claude-opus-5-5 |"))

    def test_a_maps_notes_follow_the_games_at_start(self):
        (self.games / "aa" / "tutorial01").mkdir(parents=True)
        (self.games / "aa" / "notes.md").write_text("Playing AA")
        (self.games / "aa" / "tutorial01" / "notes.md").write_text("Playing tutorial01")
        started = self.run.start("tutorial01")
        self.assertEqual(started["notes"], "Playing AA\nPlaying tutorial01")


class Server(unittest.TestCase):
    def test_it_finds_its_copy_in_the_sessions_worktree(self):
        main = Path(tempfile.mkdtemp()).resolve() / "main"
        served = main / "tools" / "playtest" / "server.py"
        served.parent.mkdir(parents=True)
        served.write_text("")
        git = ["git", "-c", "user.name=t", "-c", "user.email=t@t"]
        for args in (["init", "-q"], ["add", "."], ["commit", "-qm", "server"],
                     ["worktree", "add", "-q", "../worktree"]):
            subprocess.run([*git, "-C", main, *args], check=True)
        worktree = main.parent / "worktree"
        self.assertEqual(server.session_copy(served, worktree / "tools"),
                         (worktree, worktree / "tools" / "playtest" / "server.py"))
        self.assertIsNone(server.session_copy(served, main))
        self.assertIsNone(server.session_copy(served, tempfile.mkdtemp()))

    def test_it_answers_mcp_requests(self):
        lines = [
            {"jsonrpc": "2.0", "id": 1, "method": "initialize",
             "params": {"protocolVersion": "2025-06-18"}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
            {"jsonrpc": "2.0", "id": 3, "method": "tools/call",
             "params": {"name": "look", "arguments": {}}},
            {"jsonrpc": "2.0", "id": 4, "method": "resources/list"},
        ]
        out = io.StringIO()
        server.serve(Run(runs=tempfile.mkdtemp(), opener=Match),
                     [json.dumps(line) for line in lines], out)
        replies = [json.loads(line) for line in out.getvalue().splitlines()]
        self.assertEqual([r["id"] for r in replies], [1, 2, 3, 4])
        self.assertEqual(replies[0]["result"]["protocolVersion"], "2025-06-18")
        self.assertIn("report", [t["name"] for t in replies[1]["result"]["tools"]])
        self.assertEqual(replies[2]["result"]["isError"], True)
        self.assertEqual(replies[2]["result"]["content"][0]["text"], "no match: start one")
        self.assertEqual(replies[3]["error"]["code"], -32601)


if __name__ == "__main__":
    unittest.main()
