"""Tests for what's worked out of how a run's time went.

    python3 -m unittest discover tools/playtest
"""

import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import timeline  # noqa: E402


class Played:
    """The lines a game would keep of its frames, played as told."""

    def __init__(self):
        self.lines, self.frame, self.steps = [], 0, 0

    def add(self, ms, ticks=0, tick_ms=2, part="travel"):
        self.frame += 1
        row = {"frame": self.frame, "frame_ms": ms, "frame_ticks": ticks}
        for _ in range(ticks):
            self.steps += 1
            self.lines.append(json.dumps({**row, "copy": "game", "steps": self.steps,
                                          "tick_ms": tick_ms, "thinking_ms": 0,
                                          "parts": {part: tick_ms, "look": 0}}))
        if not ticks:
            self.lines.append(json.dumps(row))
        return self

    def play(self, seconds):
        for _ in range(int(seconds * timeline.TICKS)):
            self.add(62.5, 1)
        return self

    def pause(self, seconds):
        for _ in range(int(seconds * 10)):
            self.add(100)
        return self


def survey(n, time, *heard, speed=1.0):
    return {"survey": n, "tool": "survey", "asked": {},
            "answer": {"ok": {"survey": n, "time": time, "speed": speed, "heard": list(heard)}}}


def command(n, asked, orders):
    return {"survey": n, "tool": "command", "asked": asked, "answer": {"ok": {"orders": orders}}}


def objective(at, name, text, standing="active"):
    return {"event": "objective", "at": at, "name": name, "text": text, "standing": standing}


class Spent(unittest.TestCase):
    def test_pauses_and_falling_behind_are_told_from_playing(self):
        # 10 s played, 30 s paused, then 10 s of the match taking 20.
        game = Played().play(10).pause(30)
        for _ in range(160):
            game.add(125, 1)
        run = timeline.analysed([survey(1, 10.0), survey(2, 20.0)], game.lines, {})
        spent = run["timeline"]["spent"]
        self.assertAlmostEqual(spent["real"], 60, places=1)
        self.assertAlmostEqual(spent["paused"], 30, places=1)
        self.assertAlmostEqual(spent["behind"], 10, delta=0.2)
        self.assertAlmostEqual(spent["playing"], 20, delta=0.2)
        kinds = {one["kind"]: one["seconds"] for one in run["timeline"]["lost"]}
        self.assertAlmostEqual(kinds["thinking"], 30, places=1)
        self.assertAlmostEqual(kinds["slow"], 10, delta=0.2)

    def test_a_match_played_faster_isnt_behind(self):
        game = Played().play(1)
        for _ in range(160):
            game.add(62.5, 2)
        run = timeline.analysed([survey(1, 1.0, speed=2.0), survey(2, 21.0, speed=2.0)],
                                game.lines, {})
        self.assertAlmostEqual(run["timeline"]["spent"]["behind"], 0, places=1)

    def test_a_speed_raised_as_it_plays_isnt_falling_behind(self):
        # 20 s at speed 1, then 5 s at speed 4.
        game = Played().play(20)
        for _ in range(80):
            game.add(62.5, 4)
        speed = {"survey": 1, "tool": "speed", "asked": {"speed": 4},
                 "answer": {"ok": {"speed": 4.0}}}
        called = [survey(1, 0.1), command(1, {}, []), speed, survey(2, 40.0, speed=4.0)]
        run = timeline.analysed(called, game.lines, {})
        self.assertAlmostEqual(run["timeline"]["spent"]["behind"], 0, places=1)

    def test_a_line_cut_short_is_left_out(self):
        game = Played().play(5)
        run = timeline.analysed([survey(1, 5.0)], [*game.lines, '{"frame":81,"fra'], {})
        self.assertEqual(run["perf"]["frames"]["count"], 80)

    def test_a_survey_taken_into_a_pause_is_placed_by_its_screenshot(self):
        game = Played().play(5).pause(20).play(5).pause(1).play(5)
        clock = timeline.Clock(game.lines)
        surveys = {n: {"time": t} for n, t in enumerate([2.0, 5.0, 5.0, 8.0, 12.0], 1)}
        saved = {1: 1002, 2: 1005, 3: 1017, 4: 1028, 5: 1033}
        came = timeline.placed(surveys, clock, saved)
        self.assertAlmostEqual(came[2], 5, places=1)
        self.assertAlmostEqual(came[3], 17, places=1)
        self.assertAlmostEqual(timeline.placed(surveys, clock, {})[3], 5, places=1)

    def test_a_run_with_no_frames_kept_goes_by_game_time(self):
        run = timeline.analysed([survey(1, 5.0), survey(2, 9.0)], [], {})
        self.assertEqual((run["timeline"]["clock"], run["timeline"]["spent"], run["perf"]),
                         ("game", None, None))
        self.assertEqual([r["real"] for r in run["timeline"]["rounds"]], [5.0, 9.0])


class Told(unittest.TestCase):
    def test_an_objective_replaced_as_it_counts_up_is_one(self):
        run = timeline.analysed([
            survey(1, 10.0, objective(5, "objective_1", "Bunkers (0/2 destroyed)")),
            survey(2, 200.0, objective(150, "objective_2", "Bunkers (1/2 destroyed)")),
            survey(3, 220.0, objective(210, "objective_3", "Bunkers (2/2 destroyed)",
                                       "completed"))], [], {})
        one, = run["timeline"]["objectives"]
        self.assertEqual((one["given"], one["moved"], one["settled"]), (5, [150, 210], 210))
        self.assertEqual(one["names"], ["objective_1", "objective_2", "objective_3"])
        stuck, = run["timeline"]["lost"]
        self.assertEqual((stuck["kind"], stuck["seconds"]), ("no progress", 145))

    def test_an_order_refused_over_and_over_is_time_lost(self):
        refused = {"refused": {"error": "invalid_place", "why": "red"}}
        order = {"do": "unpack", "things": [7], "at": [1, 2]}
        called = []
        for n in range(1, 4):
            called += [survey(n, n * 10.0), command(n, {"orders": [order]}, [refused])]
        run = timeline.analysed(called, [], {})
        lost, = run["timeline"]["lost"]
        self.assertEqual((lost["kind"], lost["from_survey"], lost["to_survey"]),
                         ("refused", 1, 3))
        self.assertEqual(run["timeline"]["rounds"][0]["did"],
                         [{"asked": "unpack by 7 at [1, 2]", "refused": "invalid place: red"}])


class Ran(unittest.TestCase):
    def test_a_dip_names_the_part_that_held_it_up(self):
        # A frame's length is known a frame or two after the ticks in it.
        game = Played().play(5).add(62.5, 1, tick_ms=900, part="notice").add(62.5, 1)
        game.add(950, 1).play(10).add(400, 1).play(5)
        ran = timeline.analysed([survey(1, 20.0)], game.lines, {})["perf"]
        self.assertEqual([(d["worst_ms"], d["part"]) for d in ran["dips"]],
                         [(950, "notice"), (400, None)])
        self.assertEqual(ran["ticks"]["game"]["over"], 1)

    def test_the_frame_rate_leaves_pauses_out(self):
        game = Played().play(10)
        for _ in range(100):
            game.add(500)
        ran = timeline.analysed([survey(1, 10.0)], game.lines, {})["perf"]
        self.assertAlmostEqual(ran["fps"]["mean"], 16, places=1)
        self.assertEqual(ran["dips"], [])


if __name__ == "__main__":
    unittest.main()
