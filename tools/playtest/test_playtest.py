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


def call(n, tool, answer):
    return {"survey": n, "tool": tool, "asked": {}, "answer": answer}


def survey(n, time):
    return call(n, "survey", {"ok": {**look(time), "survey": n}})


OBJECTIVES = [{"name": "objective_1", "standing": "completed", "text": "Move"},
              {"name": "objective_2", "standing": "active", "text": "Win"}]


class Updates(unittest.TestCase):
    """What an update of a run being watched says."""

    def test_says_how_the_run_stands_and_what_came_since_the_last(self):
        seen = {**look(623.4, OBJECTIVES), "survey": 2, "resources": {"money": 443.2},
                "things": [{"section": "mine", "template": "usa_corps"},
                           {"section": "seen", "template": "ger_bunker"}],
                "heard": [{"event": "message", "kind": "company_positive", "text": "Destroyed"}]}
        refused = {"ok": {"orders": [{"do": "move", "refused": {"error": "missing"}}]}}
        called = [call(1, "command", refused), survey(1, 5), call(2, "survey", {"ok": seen}),
                  {**call(2, "command", {"ok": {"orders": []}}), "asked": {"why": "Attack"}}]
        said = playtest.update(called, had=1)
        self.assertEqual(said, "623 s, survey 2: objectives 1/2; active: Win; money 443; "
                               "has 1 usa_corps; since the last update: 1 good and 0 bad "
                               "messages, 0 refused; last command: Attack")
        self.assertIn("1 refused", playtest.update(called))

    def test_a_why_that_isnt_text_is_still_said(self):
        refused = {**call(1, "command", {"refused": {"error": "bad_request"}}), "asked": {"why": 5}}
        self.assertIn("last command: 5", playtest.update([survey(1, 5), refused]))

    def test_says_when_nothing_was_called(self):
        self.assertEqual(playtest.update([survey(1, 5)], had=1), "no calls since the last update")


class Finished(unittest.TestCase):
    """A run finished from its folder, its match ended as given."""

    def setUp(self):
        self.runs = Path(tempfile.mkdtemp())
        self.games = Path(tempfile.mkdtemp())
        self.dir = self.runs / "aa" / "tutorial01" / "modern-20261221-110000"
        (self.dir / "log").mkdir(parents=True)
        run = {"map": "tutorial01", "game": "aa", "hud": "modern", "seed": 1,
               "model": "claude-haiku-5-5", "judge": "claude-opus-5-5", "began": 0,
               "pid": 0}
        (self.dir / "run.json").write_text(json.dumps(run))
        self.ended = {"outcome": "given up: lost", "won": False, "time": 40.0, "over": False,
                      "objectives": OBJECTIVES}

    def played(self, *calls):
        (self.dir / "log" / "calls.jsonl").write_text(
            "".join(json.dumps(c) + "\n" for c in calls))
        for c in calls:
            (self.dir / "log" / f"{c['survey']:03}-screenshot.png").write_bytes(b"png")

    def test_a_call_still_being_written_is_left(self):
        self.played(survey(1, 5))
        with open(self.dir / "log" / "calls.jsonl", "a") as f:
            f.write('{"survey": 2, "to')
        self.assertEqual(len(playtest.calls(self.dir)), 1)

    def finish(self, answer=None):
        with mock.patch.object(playtest, "end_match", return_value=dict(self.ended)), \
                mock.patch.object(playtest, "PLAYING", self.runs / "playing"):
            return playtest.finish(self.dir, answer, games=self.games)

    def test_findings_keep_their_moment_and_go_into_the_report(self):
        refused = {"refused": {"error": "bad_request"}}
        some = {"ok": {"orders": [{"do": "move", "ok": [1]}, {"do": "kill", "refused": {}}]}}
        self.played(survey(1, 2.0), survey(2, 10.0), call(2, "pause", {"ok": None}),
                    survey(3, 20.0), call(3, "command", refused), call(3, "command", some),
                    survey(4, 30.0), call(4, "speed", {"ok": {"speed": 4.0}}))
        report = self.finish({"findings": [{"survey": 4, "finding": "the truck stopped"}]})
        found, = report["findings"]
        self.assertEqual([c["survey"] for c in found["calls"]], [2, 2, 3, 3, 3, 4, 4])
        self.assertEqual((found["time"], found["screenshot"]), (30.0, "log/004-screenshot.png"))
        self.assertEqual((report["surveys"], report["failed_requests"]), (4, 2))
        self.assertEqual(json.loads((self.dir / "report.json").read_text()), report)

    def test_the_page_holds_the_report_whatever_was_said(self):
        self.played(survey(1, 5.0))
        said = "it said </script><!-- and stopped"
        report = self.finish({"findings": [{"survey": 1, "finding": said}]})
        page = (self.dir / "report.html").read_text()
        self.assertNotIn(playtest.REPORT_GOES, page)
        self.assertNotIn("said </script>", page)
        line = next(line for line in page.splitlines() if line.startswith("const R = "))
        self.assertEqual(json.loads(line.removeprefix("const R = ").removesuffix(";")), report)
        self.assertEqual(report["pictures"], {"1": {"screenshot": "log/001-screenshot.png"}})

    def test_a_run_that_kept_no_calls_has_no_report_to_write_again(self):
        self.finish()
        with self.assertRaisesRegex(play.Failed, "none of its calls"):
            playtest.again(self.dir)

    def test_a_judgement_goes_into_the_report(self):
        self.played(survey(1, 5.0))
        self.finish({"findings": [{"survey": 1, "finding": "stuck"}]})
        kept = self.dir / "judgement.json"
        verdict = {"findings": [{"finding": 1, "verdict": "Game's fault", "why": "a wall"}]}
        kept.write_text(json.dumps(verdict))
        self.assertEqual(playtest.again(self.dir)["judgement"], verdict)
        self.assertEqual(json.loads((self.dir / "report.json").read_text())["judgement"], verdict)
        kept.write_text(json.dumps({"lost": [{"lost": 1, "why": "there's none"}]}))
        with self.assertRaisesRegex(play.Failed, "lost"):
            playtest.again(self.dir)

    def test_the_start_is_the_first_survey_faded_in(self):
        self.played(survey(1, 0.0), survey(2, 6.0))
        report = self.finish({"shots": [{"survey": 1, "caption": "the beach"}]})
        self.assertEqual(report["screenshots"],
                         [{"file": "log/002-screenshot.png", "caption": "The start"}])
        self.assertEqual(report["shots"], [{"survey": 1, "time": 0.0, "caption": "the beach",
                                            "file": "log/001-screenshot.png"}])

    def test_a_finding_after_the_match_is_over_is_kept(self):
        self.ended.update(outcome="match over", won=True, over=True)
        self.played(survey(1, 5.0))
        report = self.finish({"findings": [{"survey": 1, "finding": "no debriefing music"}]})
        self.assertEqual(len(report["findings"]), 1)

    def test_a_run_adds_to_its_maps_history_and_notes(self):
        self.played(survey(1, 5.0))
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
                playtest.finish(self.dir, {"findings": [{"finding": "no survey"}]},
                                games=self.games)
        ending.assert_not_called()
        report = self.finish({"findings": [{"survey": "2", "finding": "late"}], "notes": None})
        self.assertEqual(report["findings"][0]["survey"], 2)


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
        (self.dir / "log").mkdir()

    def ended(self, *looks, game=None, gave_up=None):
        """How a run whose surveys saw these ended, None being refused."""
        (self.dir / "log" / "calls.jsonl").write_text("".join(
            json.dumps(call(n, "survey", {"ok": seen} if seen else {"refused": {}})) + "\n"
            for n, seen in enumerate(looks, 1)))
        attached = {"return_value": game} if game else {"side_effect": play.Closed("gone")}
        with mock.patch.object(play, "Mcp", **attached), \
                mock.patch.object(playtest, "gone") as gone, \
                mock.patch("sys.stderr"):
            ended = playtest.end_match(self.dir, {"pid": 1}, gave_up)
        gone.assert_called_once()
        return ended

    def test_a_refusal_still_quits_the_game(self):
        game = Refusing()
        ended = self.ended(look(5.0), None, game=game)
        self.assertIn("couldn't tell", ended["outcome"])
        self.assertEqual(game.asked, ["survey", "record", "screenshot", "save", "quit"])

    def test_it_ends_as_the_last_survey_saw_it(self):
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

    def test_a_match_gone_on_to_its_debriefing_ends_as_that_says(self):
        left = {"debriefing": {"won": True, "objectives": OBJECTIVES}}
        ended = self.ended(look(5.0), left)
        self.assertEqual((ended["won"], ended["over"], ended["time"], ended["objectives"]),
                         (True, True, 5.0, OBJECTIVES))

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


class Asking(unittest.TestCase):
    def test_it_asks_in_the_session_the_game_began(self):
        served = http.server.HTTPServer(("127.0.0.1", 0), Game)
        threading.Thread(target=served.serve_forever, daemon=True).start()
        try:
            mcp = play.Mcp(served.server_address[1])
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
            play.Mcp(port)


if __name__ == "__main__":
    unittest.main()
