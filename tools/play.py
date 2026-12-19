#!/usr/bin/env python3
"""Plays a map with no window until its mission ends, doing what's asked of
it as a player would, then quits and says how it ended.

    tools/play.py MAP [--game aa|k2] [--data DIR] [--seed N]
                  [--hud modern|original] [--realtime] [--limit SECONDS] [--dev]
    tools/play.py --load SAVE [...]

Requests come on stdin, a JSON object a line, naming one of Match's
requests and its arguments by name:

    {"request": "move", "things": [4097], "to": [140, 96]}

Each is answered on stdout by a line of {"answer": ...}, or {"error": ...}
if it couldn't be done, with the game's refusal in "refused" where it
refused a press or a click, whose own "error" is its kind, such as
"dimmed" or "not_clear". Once the mission ends, a last line of
{"ended": ...} says how, and it quits, as it does when stdin ends. It exits
0 only if the player won.

As a module, Match is the same requests as methods:

    with Match("tutorial01") as match:
        match.move([4097], [140, 96])

The game folder comes from --data, else AA_INSTALL (or K2_INSTALL for K2).
It plays the game through the game's own MCP tools, on its stdin and
stdout, which offer only what a player has, so a run proves a map can be
played fairly. With --dev, the game also takes its cheats, for setting a
scenario up, and they're requests too, such as create and look's hidden.
The match stays paused between requests, and plays on only while a request
waits on it, unless --realtime has it play on in real time throughout.
A match that ends with the player not winning leaves a screenshot, a save
and the game's log, which stderr names.
"""

import argparse
import json
import math
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Real seconds the game is given to answer a request before it's taken as hung.
ANSWER_WAIT = 180
# The MCP protocol version asked for.
PROTOCOL = "2025-06-18"
# Game seconds a paused match is played on at a time while a request waits.
STEP = 0.5
# The least `advance` is asked for, which plays at least a tick.
MIN_STEP = 0.1
# Game seconds a request waits for the match to show it was done.
SHOWN_WITHIN = 5
# Game seconds played after a click that changes what's selected, as a
# person takes at least that before their next click: the map's triggers
# see the selection only once a tick has passed.
CLICK_GAP = MIN_STEP
# Game seconds `wait` allows for what it waits on unless told otherwise.
WAIT_LIMIT = 60
# Game seconds something of the player's that's moving stays in one place
# before it's taken as stuck, without the cheat that says what's stuck:
# long, since look can't tell a regiment held up from one standing to fight.
STUCK_AFTER = 60
# Where beside a place to click, in metres, when something stands on it:
# the place itself, then a ring around it, then a wider one.
BESIDE = [(0, 0)] + [(round(r * math.cos(a * math.pi / 4), 1), round(r * math.sin(a * math.pi / 4), 1))
                     for r in (3, 6) for a in range(8)]
# Real seconds a mission that's over is given to show its debriefing.
DEBRIEF_WAIT = 30
# How many lines of the game's log are shown when it ends unasked.
LOG_SHOWN = 20


class Failed(Exception):
    """A request that couldn't be done, saying why. One the game refused
    keeps the refusal as the game sent it, whose `error` is its kind."""

    def __init__(self, why, refused=None):
        super().__init__(why)
        self.refused = refused

    @property
    def kind(self):
        return self.refused and self.refused["error"]


class Closed(Failed):
    """The game is no use any more: ended, or not answering."""


class Ended(Exception):
    """The mission is over: `how` says how it ended."""

    def __init__(self, how):
        super().__init__(how["outcome"])
        self.how = how


class Mcp:
    """The game's MCP, on the stdin and stdout of the game it started,
    keeping what the screen says as it says it."""

    def __init__(self, game):
        self.game = game
        self.lines = queue.Queue()
        self.heard = []
        self.asked = 0
        threading.Thread(target=self._read, daemon=True).start()
        self._call("initialize", {"protocolVersion": PROTOCOL, "capabilities": {},
                                  "clientInfo": {"name": "play.py", "version": "1"}},
                   "initialize")
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def ask(self, request, **fields):
        """Calls the tool a request names and returns what its reply holds,
        failing on a refusal."""
        what = json.dumps({"request": request, **fields})
        result = self._call("tools/call", {"name": request, "arguments": fields}, what)
        got = result.get("structuredContent") or {}
        self.heard.extend(got.get("heard", []))
        if "refused" in got:
            raise Failed(refusal(got["refused"]), got["refused"])
        if result.get("isError"):
            said = " ".join(c.get("text", "") for c in result.get("content", []))
            raise Failed(f"{what}: {said}")
        return got.get("ok")

    def _read(self):
        for line in self.game.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def _send(self, message):
        try:
            self.game.stdin.write(json.dumps(message) + "\n")
            self.game.stdin.flush()
        except (OSError, ValueError):
            raise Closed(f"the game has ended, so took no {message.get('method')}") from None

    def _call(self, method, params, what):
        """What a JSON-RPC request comes to, once its answer comes."""
        self.asked += 1
        self._send({"jsonrpc": "2.0", "id": self.asked, "method": method, "params": params})
        while True:
            try:
                line = self.lines.get(timeout=ANSWER_WAIT)
            except queue.Empty:
                raise Closed(f"the game didn't answer {what} in {ANSWER_WAIT}s") from None
            if line is None:
                raise Closed(f"the game ended after {what}")
            answer = json.loads(line)
            if answer.get("id") != self.asked:
                continue
            if "error" in answer:
                raise Failed(f"{what}: {answer['error'].get('message')}")
            return answer["result"]


def refusal(refused):
    """A refusal in words."""
    kind = refused["error"]
    rest = {k: v for k, v in refused.items() if k != "error"}
    return f"{kind}: {json.dumps(rest)}" if rest else kind


class Match:
    """A map being played, and the requests a player can make of it. A thing
    is named by id, such as 4097, or by template, for the player's first
    of it; a place is [x, y] in metres. Given neither a map nor a save, it
    starts at the first menu, for pressing through to a match.

    Given a program, it runs that build of the game rather than building
    this checkout's; options are settings for its options file beside the
    HUD, such as {"subtitles": False}."""

    def __init__(self, map=None, game="aa", data=None, seed=1, load=None,
                 hud="modern", realtime=False, limit=None, poll=0.1, dev=False,
                 headless=True, features=(), args=(), program=None, options=None):
        data = data or os.environ.get(f"{game.upper()}_INSTALL")
        if not data:
            raise Failed(f"no game folder: give data or set {game.upper()}_INSTALL")
        if map is not None and load is not None:
            raise Failed("takes a map or a save to load, not both")
        self.realtime, self.limit, self.poll, self.dev = realtime, limit, poll, dev
        self.ended = None
        # Where each of the player's things that's moving stands, and since
        # when, by id, for telling it's stuck from look alone.
        self.stood = {}
        if program is None:
            build = ["--features", ",".join(features)] if features else []
            if subprocess.run(["cargo", "build", "--release", "--quiet", "-p", game, *build],
                              cwd=ROOT, stdout=sys.stderr).returncode:
                raise Failed(f"couldn't build {game}")
            program = ROOT / "target/release" / game
        # It runs from the checkout's root.
        program = Path(program).resolve()
        self.scratch = Path(tempfile.mkdtemp(prefix="play-"))
        # A save keeps its own map and chances.
        if load:
            match = ["--load", Path(load).resolve()]
        elif map is not None:
            match = [map, "--seed", str(seed)]
        else:
            match = []
        menus = not match
        if dev:
            match.append("--dev")
        if headless:
            match.append("--headless")
        settings = {"hud": hud, **(options or {})}
        (self.scratch / "options.toml").write_text(
            "".join(f"{k} = {json.dumps(v)}\n" for k, v in settings.items()))
        self.log = open(self.scratch / "game.log", "w")
        self.game = subprocess.Popen(
            [program, os.path.expanduser(data), *match, *args,
             "--mcp", "--options", self.scratch / "options.toml"],
            cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log,
            text=True, encoding="utf-8",
        )
        try:
            self.mcp = connect(self.game, menus=menus)
            if not menus:
                self.begun()
        except BaseException:
            self.close()
            raise

    def begun(self):
        """Waits for the match to begin, as after pressing through the
        menus to one, and pauses it unless it plays in real time."""
        until_in_match(self.mcp, self.game)
        if not self.realtime:
            self.mcp.ask("pause", paused=True)
        self.kingdom = self._seen()["kingdom"]

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def look(self, hidden=False):
        """What the player can see, as the game's `look` says it: the time,
        the kingdom played, the camera, resources, objectives, what's been
        said since the last look, what's selected, the buttons, each with
        its id and, if it can't do anything now, why it's dimmed, and the
        things the player knows of, each with whether it's the player's.
        With hidden, a cheat, also what the fog hides."""
        seen = self._seen(hidden)
        seen["said"], self.mcp.heard = self.mcp.heard, []
        return seen

    def _seen(self, hidden=False):
        """What `look` says, keeping what's been said for the next look."""
        seen = self.mcp.ask("look", **({"hidden": True} if hidden else {}))
        for thing in seen["things"]:
            thing["mine"] = thing["section"] == "mine"
            thing["x"], thing["y"] = thing["at"]
        return seen

    def select(self, things):
        """Selects things, clicking the first and shift-clicking the rest.
        Answers with the ids selected."""
        if not things:
            raise Failed("select what?")
        before = self._seen()["selected"]
        self._click_on("left", things[0])
        for other in things[1:]:
            self._click_on("left", other, held=["shift"])
        selected = self._seen()["selected"]
        if selected != before:
            self._play_on(CLICK_GAP, lambda: False, None)
        if not selected:
            raise Failed(f"clicking {' '.join(map(str, things))} selected nothing")
        missed = [t for t in things if ident(t) is not None and ident(t) not in selected]
        if missed:
            raise Failed(f"{' '.join(map(str, missed))} not selected; "
                         f"selected {' '.join(map(str, selected))}")
        return selected

    def move(self, things, to):
        """Selects things and right-clicks a place or thing. Answers once
        they're moving."""
        selected = self.select(things)
        self._click_on("right", to)
        self._until_moving(selected)
        return selected

    def attack(self, things, target):
        """Selects things, presses Attack and clicks a place or thing.
        Answers once they're moving."""
        return self.order("kill", things, target)

    def order(self, action, things, target=None):
        """Selects things and presses the action button of an order, by its
        command, such as "guard", then clicks a place or thing if it takes
        one. Answers with the ids selected once the order shows: given a
        target, once they're moving; without one, once they've stopped or
        started or gone, or the action buttons have changed."""
        selected = self.select(things)
        button = f"action.{slug(action)}"
        self._back_out(button)
        before = self._showing(selected)
        self._press(button)
        if target is not None and not self._seen().get("aiming"):
            self._play_on(SHOWN_WITHIN, lambda: self._showing(selected) != before, None)
            raise Failed(f"{button} takes no target: it was given at once, "
                         f"and {target} wasn't clicked")
        if target is None:
            self._play_on(SHOWN_WITHIN, lambda: self._showing(selected) != before,
                          f"nothing showed of {button} on {' '.join(map(str, selected))}")
        else:
            self._click_on("left", target)
            self._taken(target)
            self._until_moving(selected)
        return selected

    def recruit(self, template, building, at=None):
        """Has a building recruit a template, as its menu offers it, or
        deliver one to a place or thing, failing if the money's short.
        Answers once it's paid for, as the money shows, without waiting for
        it to come out: a later look says so, with its id."""
        self.select([building])
        menu = "recruit-location" if at is not None else "recruit"
        before = self._money()
        after = self._choose(f"action.{menu}", slug(template))
        if at is not None:
            self._click_on("left", at)
            self._taken(at)
        # Past halfway to what the hovered entry said it would leave, so
        # neither income nor upkeep is taken for paying.
        paid = (before + after) / 2 if after is not None else before
        self._play_on(SHOWN_WITHIN, lambda: self._money() < paid,
                      f"{template} wasn't paid for")

    def build(self, template, builder, at):
        """Has a builder put up a template at a place [x, y]. Answers once
        the order shows: with the site's id once it's laid, or with none
        while the builder goes there to lay it."""
        selected = self.select([builder])
        before = self._mine(template)
        self._choose("action.construct", slug(template))
        self._click_on("left", at)
        self._taken(at)
        laid = set()

        def shown():
            laid.update(self._mine(template) - before)
            return bool(laid) or self._moving(selected)
        self._play_on(SHOWN_WITHIN, shown, f"{builder} didn't take up building {template}")
        return min(laid) if laid else None

    def research(self, technology, building):
        """Has a building research a technology, as its menu offers it."""
        self.select([building])
        self._choose("action.research", slug(technology))

    def click(self, at, button="left", held=None, on="map"):
        """Clicks the map at a place or thing with a mouse button, "left" or
        "right", with keys held, such as "shift" or "ctrl"; or, on
        "minimap", the minimap where it draws that place or thing, which
        moves the view there, or gives the order being aimed there. While
        aiming, a left click fails if it isn't taken."""
        held = [held] if held else []
        if on not in ("map", "minimap"):
            raise Failed(f"a click is on the map or the minimap, not {on!r}")
        seen = self._seen()
        if on == "minimap":
            self.mcp.ask("click", mouse=button, held=held, on={"minimap": self._place(at)})
        else:
            self._click_on(button, at, held=held)
        if seen.get("aiming") and button == "left" and not held:
            self._taken(at, seen)
        if on == "map" and self._seen()["selected"] != seen["selected"]:
            self._play_on(CLICK_GAP, lambda: False, None)

    def press(self, button, mouse="left"):
        """Presses a button on screen, by the id look lists it by, failing
        if it isn't there or is dimmed."""
        self._press(button, mouse=mouse)

    def hover(self, button):
        """Holds the pointer over a button, by its id, and answers with what
        its tooltip says, such as what it costs and what it's for, then
        takes the pointer off it."""
        self.mcp.ask("hover", button=button)
        try:
            return self._seen().get("tip")
        finally:
            self.mcp.ask("hover")

    def key(self, chord):
        """Presses a key as a hotkey file writes it, such as "esc" or "ctrl-s"."""
        self.mcp.ask("key", key=chord)

    def wait(self, seconds=None, until=None, said=False):
        """Plays on for seconds of game time, or until what's named comes
        about, within seconds (WAIT_LIMIT if not given): "end", "objective
        <name> active|completed|failed", "exists <thing>", "gone <thing>" or
        "still <thing>". With said, answers early once the screen says
        something new, as a player stops to read it, and keeps in `woken`
        whether it did. Answers with the game time."""
        if seconds is None and until is None:
            raise Failed("wait takes seconds, until or both")
        heard, self.woken = len(self.mcp.heard), False

        def woke():
            self.woken = said and len(self.mcp.heard) > heard
            return self.woken
        if until is None:
            self._play_on(float(seconds), woke, None)
        else:
            limit = WAIT_LIMIT if seconds is None else float(seconds)
            awaited = self._awaited(until)
            self._play_on(limit, lambda: awaited() or woke(),
                          f"not {until} within {limit:g} game seconds")
        return self.now()

    def now(self):
        """The game time, in seconds."""
        return self._seen()["time"]

    def skip_scene(self):
        """Hurries on the scripted scene playing, as Escape does, answering
        once it's ended. Skipping plays the match on, so it's paused again
        unless it plays in real time."""
        self.mcp.ask("skip_scene")
        if not self.realtime:
            self.mcp.ask("pause", paused=True)

    def camera(self, at=None, zoom=None, pitch=None):
        """Points the camera at a place, zoomed from 0, all the way out, to
        1, all the way in, and tilted pitch degrees down, leaving what's
        left out as it is."""
        fields = {"at": list(at) if at is not None else None, "zoom": zoom, "pitch": pitch}
        self.mcp.ask("camera", **{k: v for k, v in fields.items() if v is not None})

    def screenshot(self, file):
        """Saves what the screen shows to a PNG file."""
        self.mcp.ask("screenshot", file=str(file))

    def record(self, file=None):
        """How many steps the match has played and its hash, which runs
        that have played out the same way share; given a file, also keeps
        the match so far there as a film for tgserver."""
        return self.mcp.ask("record", **({"file": str(file)} if file else {}))

    # Cheats, which the game takes only with dev.

    def create(self, template, at=None, kingdom=None):
        """Raises an organization of a template at a place, or where the
        camera points, for a kingdom by id or name, or the one played.
        Answers with what was raised, its id among it."""
        fields = {"template": template}
        if at is not None:
            fields["at"] = list(at)
        if kingdom is not None:
            fields["kingdom"] = kingdom
        return self.mcp.ask("create", **fields)

    def objects(self):
        """Everything on the map, fog or not."""
        return self.mcp.ask("objects")

    def triggers(self, id=None):
        """The map's triggers, or the one with an id with its events,
        conditions and effects."""
        return self.mcp.ask("triggers", **({} if id is None else {"id": id}))

    def play_as(self, kingdom):
        """Plays as another kingdom, by id or name, from here on."""
        self.mcp.ask("play_as", kingdom=kingdom)
        self.kingdom = self._seen()["kingdom"]
        self.stood = {}

    def destroy_selected(self):
        """Destroys what's selected."""
        self.mcp.ask("destroy_selected")

    def decide(self, kingdom, won=True):
        """Has a kingdom, by id or name, win the match, or lose it."""
        return self.mcp.ask("decide", kingdom=kingdom, won=won)

    def check(self):
        """Raises Ended once the mission is over."""
        if self.ended:
            raise Ended(self.ended)
        outcome = self.mcp.ask("outcome")
        over = outcome["over"]
        at = self.now() if over or self.limit else None
        if not over and not (self.limit and at >= self.limit):
            return
        said = ", ".join(f'"{k["name"]}" ({k["id"]}) {k["outcome"]}' for k in outcome["kingdoms"])
        won = over and any(k["id"] == self.kingdom and k["outcome"] == "won"
                           for k in outcome["kingdoms"])
        self._end(f"match over: {said}" if over else f"out of time: {said}", at, won, over)

    def _end(self, outcome, at, won=False, over=False):
        """Ends the mission, saying how, and whether the match itself is
        over, rather than given up on."""
        self.ended = {"outcome": outcome, "won": won, "time": at, "over": over}
        raise Ended(self.ended)

    def debriefing(self, file):
        """Leaves a match that's over for its debriefing, as a player would,
        pressing End Mission, and saves the debriefing, which says how each
        objective came out, to a PNG file. The match can't be played after."""
        until = time.monotonic() + DEBRIEF_WAIT
        # A mission a scripted scene ends goes to its debriefing unasked, and
        # the dialog that asks comes a frame after the match is over.
        while "debriefing.exit" not in (buttons := self._buttons()):
            if time.monotonic() > until:
                raise Failed(f"no debriefing came up; there's {', '.join(buttons) or 'nothing'}")
            if "outcome.end" in buttons:
                self.mcp.ask("press", button="outcome.end")
            else:
                time.sleep(self.poll)
        self.mcp.ask("screenshot", file=str(file))

    def close(self, leave=None):
        """Quits the game, leaving what to look into a match with, unless
        told not to: by default, if it wasn't won."""
        mcp = getattr(self, "mcp", None)
        if leave is None:
            leave = not (self.ended and self.ended["won"])
        left = []
        if mcp:
            for request, name in (("screenshot", "ended.png"), ("save", "ended.RSG")) if leave else ():
                path = self.scratch / name
                try:
                    mcp.ask(request, file=str(path))
                    left.append(f"{request} {path}")
                except Closed:
                    break
                except Failed:
                    pass
            try:
                mcp.ask("quit")
            except Failed:
                pass
        # The game ends once nothing's left asking.
        try:
            self.game.stdin.close()
        except OSError:
            pass
        try:
            status = self.game.wait(10)
        except subprocess.TimeoutExpired:
            self.game.kill()
            status = self.game.wait()
        self.log.close()
        if not leave:
            shutil.rmtree(self.scratch, ignore_errors=True)
            return
        if status:
            # Without the lines saying what was asked, which asking fills it with.
            logged = Path(self.log.name).read_text(errors="replace").splitlines()
            ended = [l for l in logged if " drive: " not in l][-LOG_SHOWN:]
            left.append(f"the game ended with status {status}; its log ends:\n  "
                        + "\n  ".join(ended))
        left.append(f"log {self.log.name}")
        print("\n".join(left), file=sys.stderr)

    def _play_on(self, limit, met, failing):
        """Plays the match on until met() holds, failing after limit game
        seconds with `failing`, or answering then if that's None. Raises
        Ended once the mission is over or a unit is stuck."""
        until = self.now() + limit
        moved = time.monotonic()
        while True:
            self.check()
            if met():
                return
            now = self.now()
            if now >= until - 1e-3:
                if failing:
                    raise Failed(failing)
                return
            stopped = Failed(f"the match stopped moving at {now:.1f} game seconds")
            if self.realtime:
                time.sleep(self.poll)
                if self.now() > now:
                    moved = time.monotonic()
                elif time.monotonic() - moved > 30:
                    raise stopped
            else:
                # At least a tick's worth, as advance plays none for less.
                step = max(MIN_STEP, min(STEP, until - now))
                if self.mcp.ask("advance", seconds=round(step, 3))["time"] <= now:
                    raise stopped
            stuck = self._stuck()
            if stuck:
                self._end("stuck:\n" + "\n".join(stuck), self.now())

    def _stuck(self):
        """What's stuck, a line each: as the cheat says, with dev; without,
        the player's things look shows moving that haven't left where they
        stand for STUCK_AFTER game seconds."""
        if self.dev:
            return [s["how"] for s in self.mcp.ask("stuck")]
        seen = self._seen()
        now, stuck, stood = seen["time"], [], {}
        for thing in seen["things"]:
            if not (thing["mine"] and thing["moving"]):
                continue
            at, since = self.stood.get(thing["id"], (None, now))
            since = since if at == thing["at"] else now
            stood[thing["id"]] = (thing["at"], since)
            if now - since >= STUCK_AFTER:
                stuck.append(f'{thing["template"]} {thing["id"]} moving at {thing["x"]:.1f} '
                             f'{thing["y"]:.1f} since {since:.1f} without leaving it')
        self.stood = stood
        return stuck

    def _click_on(self, mouse, at, held=()):
        """Clicks a thing or place on the map, as a person would: a place
        where nothing stands, beside it if something does; a thing once
        whatever's in the way has moved off it, waiting a little; a marker
        at its place."""
        held = list(held)
        if isinstance(at, (list, tuple)):
            x, y = at
            for dx, dy in BESIDE:
                try:
                    return self.mcp.ask("click", mouse=mouse, held=held,
                                         on={"map": [x + dx, y + dy]})
                except Failed as e:
                    if e.kind != "not_clear":
                        raise
                    blocked = e
            raise blocked
        found = self._things(at)
        if not found:
            raise Failed(f"the player knows of no {at}; a template names only the player's")
        # A minimap marker has nothing on the map to click but its place.
        if found[0]["kind"] == "marker":
            return self._click_on(mouse, found[0]["at"], held)
        on = {"object": found[0]["id"]}
        blocked = None

        def clicked():
            nonlocal blocked
            try:
                self.mcp.ask("click", mouse=mouse, held=held, on=on)
                return True
            except Failed as e:
                if e.kind != "not_under_cursor":
                    raise
                blocked = e
                return False

        if not clicked():
            self._play_on(SHOWN_WITHIN, clicked, str(blocked))

    def _taken(self, at, seen=None):
        """Fails if a click that aims something, such as where to unpack,
        wasn't taken: the screen is still aiming it, as it is where the
        game won't have it."""
        after = self._seen()
        if not after.get("aiming"):
            return
        tip = (after.get("tip") or (seen or {}).get("tip") or {}).get("title")
        raise Failed(f"the click at {at} wasn't taken: still aiming"
                     + (f" ({tip})" if tip else ""))

    def _place(self, at):
        """Where a place or thing is, as [x, y]."""
        if isinstance(at, (list, tuple)):
            return list(at)
        found = self._things(at)
        if not found:
            raise Failed(f"the player knows of no {at}; a template names only the player's")
        return found[0]["at"]

    def _buttons(self):
        """The buttons on screen, by id, each with why it's dimmed or None."""
        return {b["id"]: b.get("dimmed") for b in self.mcp.ask("ui")["buttons"]}

    def _press(self, button, afford=False, mouse="left"):
        """Presses a button that's there and not dimmed, failing with why if
        it isn't. One that buys something is hovered first, as a player
        would, to see what it costs, failing if the money's short; answers
        with the money it said would be left."""
        after = None
        if afford:
            try:
                self.mcp.ask("hover", button=button)
            except Failed as e:
                if e.kind != "missing":
                    raise
            else:
                after = self._after()
                self.mcp.ask("hover")
                if after is not None and after < 0:
                    raise Failed(f"{button} costs {-after:.0f} more money than there is")
        try:
            self.mcp.ask("press", button=button, mouse=mouse)
        except Failed as e:
            if e.kind == "missing":
                buttons = self._buttons()
                raise Failed(f"no {button} to press; there's {', '.join(buttons) or 'nothing'}",
                             e.refused) from None
            if e.kind == "dimmed":
                raise Failed(f"{button} is dimmed: {e.refused['why']}", e.refused) from None
            raise
        return after

    def _choose(self, menu, entry):
        """Presses an entry of a menu, opening the menu first unless it's
        open already, and answers as pressing it did."""
        buttons = self._buttons()
        offered = [b.removeprefix(f"{menu}.") for b in buttons if b.startswith(f"{menu}.")]
        if offered and entry not in offered:
            raise Failed(f"{menu} offers no {entry}; it offers {', '.join(offered)}")
        if not offered:
            self._back_out(menu)
            self._press(menu)
        return self._press(f"{menu}.{entry}", afford=True)

    def _back_out(self, button):
        """Backs out of a menu left open, as a player would, when the button
        wanted isn't on the page shown."""
        buttons = self._buttons()
        if button not in buttons and "action.cancel" in buttons:
            self.mcp.ask("press", button="action.cancel")

    def _after(self):
        """The money that what the hovered button buys would leave, if it
        buys something."""
        after = self._seen()["resources"].get("after")
        return after["money"] if after else None

    def _money(self):
        """The money the player has, as the screen shows it."""
        return self._seen()["resources"]["money"]

    def _things(self, named):
        """What the player knows of that a word names, as `look` says it:
        by id, that thing; by template, the player's."""
        things = self._seen()["things"]
        id = ident(named)
        if id is not None:
            return [t for t in things if t["id"] == id]
        return [t for t in things if t["mine"] and t["template"].lower() == str(named).lower()]

    def _mine(self, template):
        """The ids of the player's things of a template."""
        return {t["id"] for t in self._things(template)}

    def _showing(self, ids):
        """What the screen shows that an order could change: whether each
        thing is there and moving, and the action buttons, which a dialog
        it opens would cover."""
        seen = self._seen()
        things = {t["id"]: t["moving"] for t in seen["things"] if t["id"] in ids}
        return things, [b["id"] for b in seen["buttons"] if b["id"].startswith("action.")]

    def _moving(self, ids):
        return any(t["moving"] for t in self._seen()["things"] if t["id"] in ids)

    def _until_moving(self, ids):
        self._play_on(SHOWN_WITHIN, lambda: self._moving(ids),
                      f"{' '.join(map(str, ids))} didn't move")

    def _awaited(self, until):
        """What tells whether what `until` names has come about."""
        words = until.split()
        kind, what = words[0], words[1:]
        if kind == "end" and not what:
            return lambda: False  # check() ends the wait
        if kind == "objective" and len(what) == 2:
            name, state = what
            return lambda: any(o["name"] == name and o["standing"] == state
                               for o in self._seen()["objectives"])
        if kind in ("exists", "gone", "still") and len(what) == 1:
            def come():
                found = self._things(what[0])
                if kind == "still":
                    return bool(found) and not any(t["moving"] for t in found)
                return bool(found) == (kind == "exists")
            return come
        raise Failed(f"can't wait until {until!r}")


def ident(named):
    """The id a thing's name is, or None for a template."""
    if isinstance(named, int):
        return named
    return int(named) if isinstance(named, str) and named.isdigit() else None


def slug(name):
    """A part of a button's id from a name in the data, as the game makes
    it: lower case, with - for whatever isn't a letter or a digit."""
    return "-".join(re.split(r"[^0-9a-z]+", str(name).lower())).strip("-")


def connect(game, menus=False):
    """Connects to the game's MCP once it answers: in a match, or with menus
    at once."""
    try:
        mcp = Mcp(game)
        if not menus:
            until_in_match(mcp, game)
    except Closed:
        try:
            ended = game.wait(10)
        except subprocess.TimeoutExpired:
            raise
        raise Failed(f"the game ended before the match began ({ended})") from None
    return mcp


def until_in_match(mcp, game, deadline=None):
    """Waits for a match to have begun."""
    deadline = deadline or time.monotonic() + 180
    while True:
        try:
            mcp.ask("outcome")
            return
        except Closed:
            raise
        except Failed as e:
            if e.kind != "not_in_match":
                raise
        if time.monotonic() > deadline or game.poll() is not None:
            raise Failed("the game never started the match")
        time.sleep(0.2)


# The requests stdin can make: Match's, by name.
REQUESTS = {"look", "select", "move", "attack", "order", "recruit", "build", "research",
            "click", "press", "hover", "key", "wait", "record"}
# Those it can make of a game run with dev.
CHEATS = {"create", "objects", "triggers", "play_as", "decide", "destroy_selected"}


def serve(match, lines, out):
    """Answers requests, a JSON object a line, until the mission ends or
    they do."""
    requests = REQUESTS | (CHEATS if match.dev else set())
    for line in lines:
        if not line.strip():
            continue
        try:
            asked = json.loads(line)
            name = asked.pop("request", None)
            if name not in requests:
                raise Failed(f"no request {name!r}; there are {', '.join(sorted(requests))}")
            match.check()
            answer = {"answer": getattr(match, name)(**asked)}
        except Ended as e:
            answer = {"ended": e.how}
        except Closed as e:
            # Nothing more can be asked of a game that's gone.
            match.ended = {"outcome": str(e), "won": False, "time": None}
            answer = {"ended": match.ended}
        except (Failed, TypeError, ValueError, AttributeError) as e:
            answer = {"error": str(e)}
            if isinstance(e, Failed) and e.refused:
                answer["refused"] = e.refused
        print(json.dumps(answer), file=out, flush=True)
        if "ended" in answer:
            return


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("map", nargs="?")
    parser.add_argument("--game", default="aa", choices=["aa", "k2"])
    parser.add_argument("--data", help="the game's folder")
    parser.add_argument("--seed", type=int, default=1,
                        help="what the match's chances are drawn from")
    parser.add_argument("--load", type=Path, metavar="SAVE",
                        help="carry on a saved game rather than starting a map")
    parser.add_argument("--hud", default="modern", choices=["modern", "original"],
                        help="the interface to play with")
    parser.add_argument("--realtime", action="store_true",
                        help="play on in real time, rather than only while a request waits")
    parser.add_argument("--limit", type=float, metavar="SECONDS",
                        help="end the mission after this much game time")
    parser.add_argument("--dev", action="store_true",
                        help="let the game take cheats, for setting a scenario up; "
                             "leave it off to prove a map can be played fairly")
    args = parser.parse_args()
    try:
        match = Match(args.map, game=args.game, data=args.data, seed=args.seed,
                      load=args.load, hud=args.hud, realtime=args.realtime,
                      limit=args.limit, dev=args.dev)
    except Failed as e:
        sys.exit(f"play.py: {e}")
    with match:
        serve(match, sys.stdin, sys.stdout)
    sys.exit(0 if match.ended and match.ended["won"] else 1)


if __name__ == "__main__":
    main()
