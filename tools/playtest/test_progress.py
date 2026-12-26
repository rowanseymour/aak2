"""Tests for keeping the campaigns' progress and the tables that show it."""

import copy
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import progress  # noqa: E402

CAMPAIGNS = [{"name": "Allies campaign", "mission": [
    {"map": "one", "name": "One"}, {"map": "two", "name": "Two"}]}]
WON = {"won": True}
LOST = {"won": False}


def run(map="one", hud="modern", **more):
    return {"map": map, "game": "aa", "hud": hud, "began": 1798049089, **more}


class Progress(unittest.TestCase):
    def setUp(self):
        self.campaigns = copy.deepcopy(CAMPAIGNS)
        self.one, self.two = self.campaigns[0]["mission"]

    def record(self, *args):
        progress.record(self.campaigns, *args)

    def test_the_repository_tables_are_up_to_date(self):
        self.assertEqual(progress.stale(progress.load()), [])

    def test_the_file_reads_back_as_written(self):
        self.record(run(commit="abc1234"), LOST, "blocked", [7, 3])
        self.assertEqual(progress.tomllib.loads(progress.dump(self.campaigns))["campaign"],
                         self.campaigns)

    def test_a_shortfall_keeps_an_earlier_win_but_a_block_replaces_it(self):
        self.record(run(), WON, "won")
        self.record(run(), LOST, "played")
        self.assertEqual(self.one["modern"]["result"], "won")
        self.record(run(), LOST, "blocked", [7])
        self.assertEqual(self.one["modern"]["result"], "blocked")

    def test_results_that_dont_hold_together_are_refused(self):
        for args in ((run(), LOST, "won"), (run(), LOST, "blocked"),
                     (run(), LOST, "played", [7]), (run(map="other"), WON, "won")):
            with self.subTest(args), self.assertRaises(progress.Wrong):
                self.record(*args)

    def test_an_older_run_doesnt_replace_a_later_one(self):
        self.record(run(), WON, "won")
        with self.assertRaises(progress.Wrong):
            self.record({**run(), "began": run()["began"] - 3 * 86400}, LOST, "blocked", [7])
        self.assertEqual(self.one["modern"]["result"], "won")

    def test_a_win_under_either_interface_wins_the_mission(self):
        self.record(run(hud="original"), WON, "won")
        self.record(run(), LOST, "blocked", [7])
        self.record(run(map="two"), LOST, "played")
        self.assertEqual(progress.readme(self.campaigns, "a\n| Allies campaign | old |\nb"),
                         "a\n| Allies campaign   | 🟩⬜ [1 of 2 playable](docs/progress.md) |\nb")

    def test_a_persons_play_counts_as_playable_but_not_as_an_agents_win(self):
        self.one["human"] = True
        self.record(run(), LOST, "blocked", [7])
        self.assertEqual(progress.tomllib.loads(progress.dump(self.campaigns))["campaign"],
                         self.campaigns)
        self.assertIn("🟩⬜ [1 of 2 playable]",
                      progress.readme(self.campaigns, "| Allies campaign | old |"))
        self.assertIn("| One | 🟩 | 🟥 | ⬜ |", progress.page(self.campaigns, progress.WRITTEN))

    def test_the_page_shows_each_interface_and_what_blocks_it(self):
        self.record(run(commit="abc1234"), LOST, "blocked", [7])
        drawn = progress.page(self.campaigns, "Intro\n" + progress.WRITTEN + "old")
        self.assertTrue(drawn.startswith("Intro\n"))
        self.assertNotIn("old", drawn)
        self.assertIn("| One | ⬜ | 🟥 | ⬜ |", drawn)
        self.assertIn(f"([abc1234]({progress.REPO}/commit/abc1234))", drawn)
        self.assertIn(f"| [#7]({progress.REPO}/issues/7) |", drawn)
        self.assertIn("| Two | ⬜ | ⬜ | ⬜ |  |  |", drawn)

    def test_a_missions_screenshot_is_a_thumbnail_in_its_row(self):
        self.one["shot"] = 'The "last" bunker | gate'
        self.assertEqual(progress.tomllib.loads(progress.dump(self.campaigns))["campaign"],
                         self.campaigns)
        with self.assertRaises(progress.Wrong):
            progress.page(self.campaigns, progress.WRITTEN)
        with tempfile.TemporaryDirectory(dir=progress.PAGE.parent) as folder:
            shots = Path(folder)
            (shots / "one.jpg").touch()
            with mock.patch.object(progress, "SHOTS", shots):
                drawn = progress.page(self.campaigns, progress.WRITTEN)
        row = next(line for line in drawn.split("\n") if line.startswith("| One |"))
        self.assertIn(f'<img src="{shots.name}/one.jpg" width="{progress.THUMBNAIL}" '
                      'alt="One: The &quot;last&quot; bunker &#124; gate"', row)
        self.assertNotIn("two.jpg", drawn)


if __name__ == "__main__":
    unittest.main()
