"""Tests for what a playtest does without a game or a model: the tools it
offers, how it passes the game's on, and what a run leaves.

    python3 -m unittest discover tools/playtest
"""

import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import server  # noqa: E402
from session import TOOLS, Run, forwarded, play  # noqa: E402


def thing(id, at, mine=False, moving=False):
    return {"section": "mine" if mine else "seen", "kind": "organization",
            "template": "regiment_rus_infantry", "id": id, "kingdom": 1, "at": at,
            "health": 1.0, "moving": moving, "mine": mine}


# The game's tools as it lists them, cut down.
LISTED = [
    {"name": "turn", "description": "Plays a turn", "inputSchema": {"type": "object"},
     "outputSchema": {"type": "object"}},
    {"name": "look", "description": "What the screen shows", "inputSchema": {"type": "object"}},
    {"name": "press", "description": "Presses a button", "inputSchema": {"type": "object"}},
]


class Mcp:
    """Stands in for the game's MCP: a turn plays time on, and says so."""

    def __init__(self, match):
        self.match = match

    def call(self, tool, arguments):
        if tool == "turn":
            if arguments.get("orders") == ["refuse"]:
                refused = {"error": "bad_request", "why": "no such order"}
                return {"isError": True, "content": [{"type": "text", "text": "refused"}],
                        "structuredContent": {"refused": refused}}
            self.match.wait(arguments.get("at_most", 60))
            orders = [{"do": "move", "refused": {"error": "dimmed"}}] * len(
                arguments.get("orders", []))
            turned = {"orders": orders, "look": {"time": self.match.time}}
            if "special" in arguments:
                turned["special"] = {"refused": {"error": "missing"}}
            return {"content": [{"type": "text", "text": json.dumps(turned)}],
                    "structuredContent": turned}
        if tool in ("minimap", "overhead"):
            Path(arguments["file"]).write_bytes(b"png")
            ok = {"file": arguments["file"], "step": 50.0}
            heard = [{"event": "subtitle", "at": self.match.time, "text": tool}]
            return {"content": [], "structuredContent": {"ok": ok, "heard": heard}}
        raise AssertionError(tool)

    def ask(self, request, **fields):
        return None


class Match:
    """Stands in for play.Match: a match whose things are what it's given."""

    def __init__(self, map, **_):
        self.mcp = Mcp(self)
        self.scratch = tempfile.mkdtemp()
        self.time, self.steps, self.won = 0.0, 0, False
        self.things = [thing(1, [10.0, 20.0], mine=True), thing(2, [50.0, 50.0])]
        self.closed = None
        self.objectives = [{"name": "objective_1", "standing": "completed", "text": "Move"},
                           {"name": "objective_2", "standing": "active", "text": "Win"}]
        self.at, self.cameras = {"at": [0.0, 0.0], "zoom": 0.5}, []

    def look(self):
        return {"time": self.time, "things": [dict(t) for t in self.things],
                "buttons": [], "heard": [], "objectives": list(self.objectives),
                "camera": dict(self.at)}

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
        return {"steps": self.steps, "orders": 0, "hash": f"{self.steps:016x}"}

    def wait(self, seconds):
        self.time += seconds
        self.steps += int(seconds * 16)

    def check(self):
        if self.won:
            raise play.Ended({"outcome": "match over", "won": True, "time": self.time,
                              "over": True})

    def debriefing(self, file):
        Path(file).write_bytes(b"png")

    def close(self, leave=None):
        self.closed = leave


class Tools(unittest.TestCase):
    def test_the_game_s_turn_is_passed_on_beside_the_runs_own(self):
        run = Run(runs=tempfile.mkdtemp(), opener=Match, lister=lambda: LISTED)
        names = [t["name"] for t in run.tools()]
        self.assertEqual(names, ["turn", *TOOLS])
        turn, = forwarded(LISTED)
        self.assertEqual(turn, {k: v for k, v in LISTED[0].items() if k != "outputSchema"})
        for t in TOOLS.values():
            self.assertFalse(t["inputSchema"]["additionalProperties"])
            json.dumps(t)

    def test_the_game_s_tools_are_those_its_program_lists(self):
        listed = json.dumps(LISTED)
        program = Path(tempfile.mkdtemp()) / "aa"
        program.write_text(f"#!/bin/sh\necho '{listed}'\n")
        program.chmod(0o755)
        self.assertEqual(play.tools(program=program), LISTED)


class Waits(unittest.TestCase):
    def test_a_wait_until_fails_if_play_stops_for_time(self):
        match = object.__new__(play.Match)
        stopped = [{"why": "time"}]
        match.ask = lambda tool, **f: {"to": 20.0, "stopped": stopped}
        with self.assertRaisesRegex(play.Failed, "within 20 game seconds"):
            match.wait(seconds=20, until="objective objective_11 completed")
        stopped[0]["why"] = "until"
        self.assertEqual(match.wait(until="idle 4097"), 20.0)


class Runs(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.games = Path(tempfile.mkdtemp())
        self.run = Run(runs=self.dir, opener=Match, games=self.games, lister=lambda: LISTED)

    def logged(self):
        return [json.loads(line) for line in (self.run.dir / "log.jsonl").read_text().splitlines()]

    def test_a_turn_is_passed_on_and_logged_with_its_why_and_the_hash(self):
        started = self.run.start("tutorial01")
        self.assertEqual(len(started["look"]["things"]), 2)
        turned = self.run.call("turn", {"orders": [{"things": [1], "do": "move"}], "at_most": 2,
                                        "why": "to see what it can do"})
        self.assertEqual(turned["look"], {"time": 2.0})
        pictures = turned["pictures"]
        self.assertTrue(pictures["minimap"]["file"].endswith("turns/001-minimap.png"))
        self.assertTrue(Path(pictures["overhead"]["file"]).exists())
        self.assertEqual(pictures["overhead"]["step"], 50.0)
        self.assertEqual([h["text"] for h in turned["heard"]], ["minimap", "overhead"])
        self.assertIn("000-minimap.png", started["pictures"]["minimap"]["file"])
        with self.assertRaises(play.Failed):
            self.run.call("turn", {"orders": ["refuse"]})
        entries = self.logged()
        self.assertEqual(entries[0]["start"]["map"], "tutorial01")
        turn, refused = entries[1], entries[2]
        self.assertEqual(turn["args"]["why"], "to see what it can do")
        self.assertEqual(turn["answer"]["look"], {"time": 2.0})
        self.assertEqual(turn["record"]["hash"], f"{32:016x}")
        self.assertEqual(refused["refused"], {"error": "bad_request", "why": "no such order"})
        self.assertEqual(self.run.failed, 2, "the refused order and the refused turn")
        self.run.call("turn", {"special": {"op": "flare"}, "at_most": 0})
        self.assertEqual(self.run.failed, 3, "and a refused special operation")
        for _ in range(2):
            self.run.call("turn", {"at_most": 0})
        turns = sorted(f.name for f in (self.run.dir / "turns").iterdir())
        self.assertEqual(len([f for f in turns if "overhead" in f]), 5, "none for the refused turn")

    def test_findings_keep_their_moment_and_go_into_the_report(self):
        self.run.start("tutorial01")
        self.run.call("turn", {"at_most": 0})
        self.run.call("turn", {"at_most": 1})
        self.run.call("report", {"finding": "the regiment's tooltip names no cost"})
        self.run.match.won = True
        ended = self.run.call("turn", {"at_most": 10})
        self.assertTrue(ended["ended"]["won"])
        self.assertIs(self.run.match.closed, False)
        report = json.loads((self.run.dir / "report.json").read_text())
        found, = report["findings"]
        self.assertEqual([c["tool"] for c in found["calls"]], ["turn", "turn"])
        self.assertEqual(found["screenshot"], "finding-1.png")
        self.assertTrue((self.run.dir / "ended.png").exists())
        written = (self.run.dir / "report.md").read_text()
        self.assertIn("![The debriefing](debriefing.png)", written)
        self.assertIn("names no cost", written)
        self.assertEqual(len(found["look"]["things"]), 2)
        self.assertEqual(self.logged()[-1]["ended"]["won"], True)
        self.assertTrue((self.run.dir / "match.film").exists())
        with self.assertRaises(play.Failed):
            self.run.call("turn", {})

    def test_a_run_ends_unwon_once_its_turns_are_used(self):
        self.run.start("tutorial01", turns=2)
        self.run.call("turn", {"at_most": 0})
        self.run.call("turn", {"at_most": 0})
        ended = self.run.call("turn", {"at_most": 0})
        self.assertEqual(ended["ended"]["outcome"], "out of turns: 2")
        self.assertFalse(ended["ended"]["won"])
        self.assertIs(self.run.match.closed, True)

    def test_screenshots_go_into_the_report_with_the_camera_put_back(self):
        self.run.start("tutorial01")
        self.run.call("turn", {"at_most": 2})
        self.assertFalse((self.run.dir / "start.png").exists())
        self.run.call("turn", {"at_most": 4})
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
        started = self.run.start("tutorial01")
        self.assertIn("north of the start", started["notes"])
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
        (self.games / "aa" / "notes.md").write_text("Playing AA\n")
        (self.games / "aa" / "tutorial01" / "notes.md").write_text("Playing tutorial01\n")
        started = self.run.start("tutorial01")
        self.assertIn("Playing AA\nPlaying tutorial01", started["notes"])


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
             "params": {"name": "turn", "arguments": {}}},
            {"jsonrpc": "2.0", "id": 4, "method": "resources/list"},
        ]
        out = io.StringIO()
        run = Run(runs=tempfile.mkdtemp(), opener=Match, lister=lambda: LISTED)
        server.serve(run, [json.dumps(line) for line in lines], out)
        replies = [json.loads(line) for line in out.getvalue().splitlines()]
        self.assertEqual([r["id"] for r in replies], [1, 2, 3, 4])
        self.assertEqual(replies[0]["result"]["protocolVersion"], "2025-06-18")
        names = [t["name"] for t in replies[1]["result"]["tools"]]
        self.assertIn("turn", names)
        self.assertIn("report", names)
        self.assertNotIn("press", names)
        self.assertEqual(replies[2]["result"]["isError"], True)
        self.assertEqual(replies[2]["result"]["content"][0]["text"], "no match: start one")
        self.assertEqual(replies[3]["error"]["code"], -32601)


if __name__ == "__main__":
    unittest.main()
