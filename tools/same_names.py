#!/usr/bin/env python3
"""Checks that both interfaces give a match's buttons the same names, so a
script works the same under either: plays the same few screens of a map
under each and compares what `ui` lists, apart from the buttons only one
interface has. Exits non-zero, saying what differs, if they don't match.

    tools/same_names.py [MAP] [--data DIR]
"""

import argparse
import sys

import play

# Buttons only one interface has, and why.
ONLY_ONE = {
    "control.menu": "the original's menu button; ours opens the menu by key",
    "control.supply-border": "the original's supply border switch; ours is a key",
    "groups.toggle": "the original folds its control groups away; ours always shows them",
    "special_ops.toggle": "the original folds its special operations away; ours always shows them",
    "formation.picker": "ours keeps the formations behind a picker, opened here to list them",
}


def screens(match):
    """The buttons of each screen visited, by screen, in a match against
    the map's start."""
    mine = lambda: [t for t in match.look()["things"] if t["mine"]]
    corps = next(t for t in mine() if t["template"].endswith("corps"))
    # A regiment to attach to an HQ, raised where the camera starts, on the
    # player's corps, which it's moved off.
    regiment = match.create("regiment_usa_infantry")["id"]

    def listed():
        if "formation.picker" in match._buttons():
            match.press("formation.picker")
            match.wait(seconds=0.2)
        # A list, not _buttons()'s dict, to see an id given twice.
        return [b["id"] for b in match.mcp.ask("ui")["buttons"]]

    seen = {"start": listed()}
    match.move([regiment], [corps["x"] + 25, corps["y"] + 25])
    # It sets off once the match plays on.
    match.wait(1)
    match.until(lambda seen: not any(t["id"] == regiment and t["moving"] for t in seen["things"]),
                f"{regiment} idle")
    match.recruit("regiment_usa_hq_infantry", corps["id"])
    divisions = lambda seen: [t["id"] for t in seen["things"]
                              if t["mine"] and t["template"] == "regiment_usa_hq_infantry"]
    division = divisions(match.until(divisions, "a division HQ out", seconds=300))[0]
    # Two of a kind queued, to name the second by its number.
    match.select([corps["id"]])
    for _ in range(2):
        if "action.recruit" in match._buttons():
            match.press("action.recruit")
        match.press("action.recruit.usa-truck-supply")
        match.wait(seconds=0.2)
    seen["corps"] = listed()
    match.select([regiment])
    seen["regiment"] = listed()
    match.order("hq_attach", [regiment])
    match.wait(seconds=1)
    match.select([division])
    seen["division"] = listed()
    return seen


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("map", nargs="?", default="(2v2)Berlin")
    parser.add_argument("--data")
    args = parser.parse_args()
    seen = {}
    for hud in ("modern", "original"):
        with play.Match(args.map, data=args.data, hud=hud, limit=900, dev=True) as match:
            seen[hud] = screens(match)
    differ = False
    for screen, ours in seen["modern"].items():
        theirs = seen["original"][screen]
        for hud, names in (("modern", ours), ("original", theirs)):
            twice = sorted({n for n in names if names.count(n) > 1})
            if twice:
                differ = True
                print(f"{screen}: {hud} names more than one button {', '.join(twice)}")
        for hud, names, other in (("modern", ours, theirs), ("original", theirs, ours)):
            alone = sorted(set(names) - set(other) - set(ONLY_ONE))
            if alone:
                differ = True
                print(f"{screen}: only {hud} has {', '.join(alone)}")
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
