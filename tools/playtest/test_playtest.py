"""Tests for what a playtest does without a game or a model: reaching the
game's MCP, and what a run leaves once it's finished.

    python3 -m unittest discover tools/playtest
"""

import http.server
import json
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import playtest  # noqa: E402
from playtest import play  # noqa: E402


def look(time, objectives=()):
    return {"time": time, "things": [], "objectives": list(objectives)}


def turn(n, time, asked=None, answer=None):
    answer = answer if answer is not None else {"orders": [], "look": look(time)}
    return {"turn": n, "asked": asked or {"why": f"turn {n}"}, "answer": answer}


OBJECTIVES = [{"name": "objective_1", "standing": "completed", "text": "Move"},
              {"name": "objective_2", "standing": "active", "text": "Win"}]


class Finished(unittest.TestCase):
    """A run finished from its folder, its match ended as given."""

    def setUp(self):
        self.runs = Path(tempfile.mkdtemp())
        self.games = Path(tempfile.mkdtemp())
        self.dir = self.runs / "aa" / "tutorial01" / "modern-20261221-110000"
        (self.dir / "turns").mkdir(parents=True)
        run = {"map": "tutorial01", "game": "aa", "hud": "modern", "seed": 1,
               "model": "claude-haiku-5-5", "judge": "claude-opus-5-5", "began": 0,
               "pid": 0}
        (self.dir / "run.json").write_text(json.dumps(run))
        self.ended = {"outcome": "given up: lost", "won": False, "time": 40.0, "over": False,
                      "objectives": OBJECTIVES}

    def played(self, *turns):
        (self.dir / "turns" / "turns.jsonl").write_text(
            "".join(json.dumps(t) + "\n" for t in turns))
        for t in turns:
            (self.dir / "turns" / f"{t['turn']:03}-screenshot.png").write_bytes(b"png")

    def finish(self, answer=None):
        with mock.patch.object(playtest, "end_match", return_value=dict(self.ended)), \
                mock.patch.object(playtest, "PLAYING", self.runs / "playing"):
            return playtest.finish(self.dir, answer, games=self.games)

    def test_findings_keep_their_moment_and_go_into_the_report(self):
        refused = {"refused": {"error": "bad_request"}, "heard": []}
        self.played(turn(1, 2.0), turn(2, 10.0), turn(3, 20.0, answer=refused), turn(4, 30.0))
        report = self.finish({"findings": [{"turn": 4, "finding": "the truck stopped"}]})
        found, = report["findings"]
        self.assertEqual([t["turn"] for t in found["turns"]], [2, 3, 4])
        self.assertEqual((found["time"], found["screenshot"]), (30.0, "turns/004-screenshot.png"))
        self.assertEqual((report["turns_used"], report["failed_requests"]), (4, 1))
        written = (self.dir / "report.md").read_text()
        self.assertIn("### 1. At turn 4, 30 game seconds\n\nthe truck stopped", written)
        self.assertIn("## Objectives: 1/2 completed", written)
        self.assertEqual(json.loads((self.dir / "report.json").read_text()), report)

    def test_the_start_is_the_first_turn_faded_in(self):
        self.played(turn(1, 0.0), turn(2, 6.0))
        report = self.finish({"shots": [{"turn": 1, "caption": "the beach"}]})
        self.assertEqual(report["screenshots"],
                         [{"file": "turns/002-screenshot.png", "caption": "The start"}])
        self.assertEqual(report["shots"], [{"turn": 1, "time": 0.0, "caption": "the beach",
                                            "file": "turns/001-screenshot.png"}])

    def test_a_finding_after_the_match_is_over_is_kept(self):
        self.ended.update(outcome="match over", won=True, over=True)
        self.played(turn(1, 5.0))
        report = self.finish({"findings": [{"turn": 1, "finding": "no debriefing music"}]})
        self.assertEqual(len(report["findings"]), 1)

    def test_a_run_adds_to_its_maps_history_and_notes(self):
        self.played(turn(1, 5.0))
        self.finish({"notes": ["the Corps HQ is north of the start"]})
        self.ended["outcome"] = "match over"
        self.finish()
        rows = (self.dir.parent / "history.md").read_text().splitlines()
        self.assertIn("| claude-haiku-5-5 | modern | given up |", rows[-2])
        self.assertIn("| 1/2 | 0 | modern-20261221-110000 | claude-opus-5-5 |", rows[-2])
        self.assertIn("| match over |", rows[-1])
        notes = (self.games / "aa" / "tutorial01" / "notes.md").read_text()
        self.assertEqual(notes, "# Playing tutorial01\n\n- the Corps HQ is north of the start\n")

    def test_a_history_with_fewer_columns_takes_the_new_ones(self):
        old = "| 2026-12-18 | claude-opus-5-5 | modern | won | 1 s | 1 | 1 | 0/0 | 0 | run |"
        (self.dir.parent / "history.md").write_text(
            "# History\n\n| Began | Model |\n|---|---|\n" + old + "\n")
        self.finish()
        rows = (self.dir.parent / "history.md").read_text().splitlines()
        self.assertIn("| Judge |", rows[4])
        self.assertEqual(rows[6], old)
        self.assertTrue(rows[7].endswith("| claude-opus-5-5 |"))

    def test_the_run_playing_is_forgotten_once_finished(self):
        (self.runs / "playing").write_text(f"{self.dir}\n")
        self.finish()
        self.assertFalse((self.runs / "playing").exists())


    def test_a_bad_answer_is_refused_before_the_match_ends(self):
        with mock.patch.object(playtest, "end_match") as ending:
            with self.assertRaisesRegex(play.Failed, "findings"):
                playtest.finish(self.dir, {"findings": [{"finding": "no turn"}]},
                                games=self.games)
        ending.assert_not_called()
        report = self.finish({"findings": [{"turn": "2", "finding": "late"}], "notes": None})
        self.assertEqual(report["findings"][0]["turn"], 2)


class Refusing:
    """Stands in for the game's MCP once its match is gone."""

    def __init__(self):
        self.asked = []

    def ask(self, request, **_):
        self.asked.append(request)
        if request != "quit":
            raise play.Failed(f"{request}: not_in_match")


class Ending(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        (self.dir / "turns").mkdir()

    def ended(self, *looks, game=None, gave_up=None):
        """How a run whose turns saw these ended."""
        (self.dir / "turns" / "turns.jsonl").write_text("".join(
            json.dumps(turn(n, 0, answer={"orders": [], "look": seen})) + "\n"
            for n, seen in enumerate(looks, 1)))
        attached = {"return_value": game} if game else {"side_effect": play.Closed("gone")}
        with mock.patch.object(play, "Attached", **attached), \
                mock.patch.object(playtest, "gone") as gone, \
                mock.patch("sys.stderr"):
            ended = playtest.end_match(self.dir, {"pid": 1}, gave_up)
        gone.assert_called_once()
        return ended

    def test_a_refusal_still_quits_the_game(self):
        game = Refusing()
        ended = self.ended(look(5.0), None, game=game)
        self.assertIn("couldn't tell", ended["outcome"])
        self.assertEqual(game.asked, ["record", "screenshot", "save", "quit"])

    def test_it_ends_as_the_last_turn_saw_it(self):
        sides = [{"name": "USA", "id": 1, "outcome": "won"},
                 {"name": "Japan", "id": 2, "outcome": "lost"}]
        over = {**look(40.0, OBJECTIVES), "kingdom": 1, "outcome": sides}
        ended = self.ended(look(5.0), over)
        self.assertEqual(ended, {"outcome": 'match over: "USA" (1) won, "Japan" (2) lost',
                                 "won": True, "time": 40.0, "over": True,
                                 "objectives": OBJECTIVES})
        self.assertFalse(self.ended({**over, "kingdom": 2})["won"])
        ended = self.ended(look(5.0), gave_up="lost", game=Refusing())
        self.assertEqual((ended["outcome"], ended["time"]), ("given up: lost", 5.0))
        self.assertEqual(self.ended(game=Refusing())["outcome"], "given up")

    def test_a_game_that_ended_before_its_match_did_is_said_to_have(self):
        ended = self.ended(look(5.0), gave_up="no answer")
        self.assertEqual((ended["outcome"], ended["time"]), ("the game had ended: gone", 5.0))

    def test_a_pid_that_isnt_the_runs_game_is_left_alone(self):
        with mock.patch.object(os, "kill") as kill:
            playtest.gone(os.getpid(), Path(tempfile.mkdtemp()))
        kill.assert_not_called()


class Game(http.server.BaseHTTPRequestHandler):
    """Stands in for the game's MCP over HTTP: a session from initialize
    on, and record as its only tool."""

    asked = []

    def do_POST(self):
        message = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        Game.asked.append((message.get("method"), self.headers.get("Mcp-Session-Id")))
        self.send_response(200 if "id" in message else 202)
        self.send_header("Content-Type", "application/json")
        if message.get("method") == "initialize":
            self.send_header("Mcp-Session-Id", "s1")
        self.end_headers()
        if "id" in message:
            result = {"structuredContent": {"ok": {"steps": 3}, "heard": []}}
            self.wfile.write(json.dumps({"jsonrpc": "2.0", "id": message["id"],
                                         "result": result}).encode())

    def log_message(self, *_):
        pass


class Attached(unittest.TestCase):
    def test_it_asks_in_the_session_the_game_began(self):
        served = http.server.HTTPServer(("127.0.0.1", 0), Game)
        threading.Thread(target=served.serve_forever, daemon=True).start()
        try:
            mcp = play.Attached(served.server_address[1])
            self.assertEqual(mcp.ask("record"), {"steps": 3})
        finally:
            served.shutdown()
            served.server_close()
        self.assertEqual(Game.asked, [("initialize", None), ("notifications/initialized", "s1"),
                                      ("tools/call", "s1")])

    def test_no_game_on_the_port_is_closed(self):
        served = http.server.HTTPServer(("127.0.0.1", 0), Game)
        port = served.server_address[1]
        served.server_close()
        with self.assertRaises(play.Closed):
            play.Attached(port)


class Waits(unittest.TestCase):
    def test_a_wait_until_fails_if_play_stops_for_time(self):
        match = object.__new__(play.Match)
        stopped = [{"why": "time"}]
        match.ask = lambda tool, **f: {"to": 20.0, "stopped": stopped}
        with self.assertRaisesRegex(play.Failed, "within 20 game seconds"):
            match.wait(seconds=20, until="objective objective_11 completed")
        stopped[0]["why"] = "until"
        self.assertEqual(match.wait(until="idle 4097"), 20.0)


if __name__ == "__main__":
    unittest.main()
