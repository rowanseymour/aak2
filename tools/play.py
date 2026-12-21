#!/usr/bin/env python3
"""Plays a map with no window until its mission ends, doing what's asked of
it as a player would, then quits and says how it ended.

    tools/play.py MAP [--game aa|k2] [--data DIR] [--seed N]
                  [--hud modern|original] [--realtime] [--limit SECONDS] [--dev]
    tools/play.py --load SAVE [...]

Requests come on stdin, a JSON object a line, naming one of the game's MCP
tools and its arguments by name, such as a turn of orders:

    {"request": "turn", "orders": [{"things": [4097], "do": "move", "at": [140, 96]}]}

Each is answered on stdout by a line of {"answer": ...}, or {"error": ...}
if it couldn't be done, with the game's refusal in "refused", whose own
"error" is its kind, such as "dimmed" or "out_of_sight". Once the mission ends,
a last line of {"ended": ...} says how, and it quits, as it does when stdin
ends. It exits 0 only if the player won.

As a module, Match asks the same tools, as methods taking their arguments:

    with Match("tutorial01") as match:
        match.move([4097], [140, 96])
        match.turn(orders=[{"things": [4097], "do": "select"}], at_most=30)

The game folder comes from --data, else AA_INSTALL (or K2_INSTALL for K2).
It plays the game through the game's own MCP tools, on its stdin and
stdout, which offer only what a player has, so a run proves a map can be
played fairly. The orders, and playing on until something needs the
player, are the game's own; this only starts the match, ends it and says
how. With --dev, the game also takes its cheats, for setting a scenario
up, such as create and look's hidden. The match stays paused between
requests, and plays on only while one plays it on, unless --realtime has
it play on in real time throughout. A match that ends with the player not
winning leaves a screenshot, a save and the game's log, which stderr names.
"""

import argparse
import json
import os
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Real seconds the game is given to answer a request before it's taken as hung.
ANSWER_WAIT = 600
# The MCP protocol version asked for.
PROTOCOL = "2025-06-18"
# Game seconds `wait` allows for what it waits on unless told otherwise.
WAIT_LIMIT = 60
# Game seconds something of the player's that's moving stays in one place
# before it's taken as stuck, without the cheat that says what's stuck:
# long, since look can't tell a regiment held up from one standing to fight.
STUCK_AFTER = 60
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

    def call(self, tool, arguments):
        """Calls a tool, answering with its result as the game sent it."""
        what = json.dumps({"request": tool, **arguments})
        result = self._call("tools/call", {"name": tool, "arguments": arguments}, what)
        self.heard.extend((result.get("structuredContent") or {}).get("heard", []))
        return result

    def ask(self, request, **fields):
        """Calls the tool a request names and returns what its reply holds,
        failing on a refusal."""
        result = self.call(request, fields)
        got = result.get("structuredContent") or {}
        if "refused" in got:
            raise Failed(refusal(got["refused"]), got["refused"])
        if result.get("isError"):
            said = " ".join(c.get("text", "") for c in result.get("content", []))
            raise Failed(f"{request}: {said}")
        return got if request == "turn" else got.get("ok")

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


class Attached(Mcp):
    """The MCP of a game already running, over HTTP on a port of this
    machine, as `--mcp <port>` serves it."""

    def __init__(self, port):
        self.url = f"http://127.0.0.1:{port}/mcp"
        # Straight to this machine, whatever proxy the environment names.
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.session = None
        self.heard = []
        self.asked = 0
        self._call("initialize", {"protocolVersion": PROTOCOL, "capabilities": {},
                                  "clientInfo": {"name": "play.py", "version": "1"}},
                   "initialize")
        self._post({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def _post(self, message):
        """What the game answers a message with, if anything."""
        headers = {"Content-Type": "application/json",
                   "Accept": "application/json, text/event-stream",
                   "MCP-Protocol-Version": PROTOCOL}
        if self.session:
            headers["Mcp-Session-Id"] = self.session
        asked = urllib.request.Request(self.url, json.dumps(message).encode(), headers)
        try:
            with self.opener.open(asked, timeout=ANSWER_WAIT) as answered:
                self.session = answered.headers.get("Mcp-Session-Id") or self.session
                body = answered.read()
        except urllib.error.HTTPError as e:
            raise Failed(f"{message.get('method')}: HTTP {e.code}") from None
        except OSError as e:
            raise Closed(f"no game answers at {self.url}: {e}") from None
        return json.loads(body) if body.strip() else None

    def _call(self, method, params, what):
        self.asked += 1
        answer = self._post({"jsonrpc": "2.0", "id": self.asked, "method": method,
                             "params": params})
        if answer is None:
            raise Closed(f"the game didn't answer {what}")
        if "error" in answer:
            raise Failed(f"{what}: {answer['error'].get('message')}")
        return answer["result"]


def debrief(mcp, file, poll=0.1):
    """Leaves a match that's over for its debriefing, as a player would,
    pressing End Mission, and saves the debriefing, which says how each
    objective came out, to a PNG file. The match can't be played after."""
    until = time.monotonic() + DEBRIEF_WAIT
    # A mission a scripted scene ends goes to its debriefing unasked, and
    # the dialog that asks comes a frame after the match is over.
    while "debriefing.exit" not in (buttons := [b["id"] for b in mcp.ask("ui")["buttons"]]):
        if time.monotonic() > until:
            raise Failed(f"no debriefing came up; there's {', '.join(buttons) or 'nothing'}")
        if "outcome.end" in buttons:
            mcp.ask("press", button="outcome.end")
        else:
            time.sleep(poll)
    mcp.ask("screenshot", file=str(file))


def refusal(refused):
    """A refusal in words."""
    kind = refused["error"]
    rest = {k: v for k, v in refused.items() if k != "error"}
    return f"{kind}: {json.dumps(rest)}" if rest else kind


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


def build(game="aa", features=()):
    """Builds a game's program from this checkout, answering with where it is."""
    flags = ["--features", ",".join(features)] if features else []
    if subprocess.run(["cargo", "build", "--release", "--quiet", "-p", game, *flags],
                      cwd=ROOT, stdout=sys.stderr).returncode:
        raise Failed(f"couldn't build {game}")
    return ROOT / "target/release" / game


class Match:
    """A map being played, and the game's tools, as methods taking their
    arguments by name, such as match.turn(orders=[...]). A thing is named
    by id, such as 4097, or by template, for the player's first of it; a
    place is [x, y] in metres. Given neither a map nor a save, it starts at
    the first menu, for pressing through to a match.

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
        # It runs from the checkout's root.
        program = Path(program).resolve() if program else build(game, features)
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

    def __getattr__(self, tool):
        """A tool of the game's, by name, as a method taking its arguments."""
        if tool.startswith("_") or "mcp" not in self.__dict__:
            raise AttributeError(tool)
        return lambda **fields: self.ask(tool, **fields)

    def ask(self, tool, **fields):
        """Calls a tool of the game's, answering with what it found, once the
        mission's been checked for having ended."""
        self.check()
        try:
            return self.mcp.ask(tool, **fields)
        finally:
            self.check()

    def look(self, hidden=False):
        """What the player can see, as the game's `look` says it, with what's
        been said since the last look. With hidden, a cheat, also what the
        fog hides."""
        seen = self._seen(hidden)
        seen["heard"], self.mcp.heard = self.mcp.heard, []
        return seen

    def _seen(self, hidden=False):
        """What `look` says, keeping what's been said for the next look."""
        seen = self.mcp.ask("look", **({"hidden": True} if hidden else {}))
        for thing in seen["things"]:
            thing["mine"] = thing["section"] == "mine"
            thing["x"], thing["y"] = thing["at"]
        return seen

    # Orders and requests the scripts give by position.

    def select(self, things):
        return self.ask("select", things=list(things))

    def move(self, things, to):
        return self.ask("move", things=list(things), to=to)

    def order(self, action, things, target=None):
        fields = {} if target is None else {"target": target}
        return self.ask("order", action=action, things=list(things), **fields)

    def recruit(self, template, building, at=None):
        fields = {} if at is None else {"at": at}
        return self.ask("recruit", template=template, building=building, **fields)

    def press(self, button, mouse="left"):
        return self.ask("press", button=button, mouse=mouse)

    def camera(self, at=None, zoom=None, pitch=None):
        fields = {"at": list(at) if at is not None else None, "zoom": zoom, "pitch": pitch}
        return self.ask("camera", **{k: v for k, v in fields.items() if v is not None})

    def screenshot(self, file):
        return self.mcp.ask("screenshot", file=str(file))

    def skip_scene(self):
        """Hurries on the scripted scene playing, as Escape does. Skipping
        plays the match on, so it's paused again unless it plays in real
        time."""
        self.ask("skip_scene")
        if not self.realtime:
            self.mcp.ask("pause", paused=True)

    def create(self, template, at=None, kingdom=None):
        fields = {"at": list(at) if at is not None else None, "kingdom": kingdom}
        return self.ask("create", template=template,
                        **{k: v for k, v in fields.items() if v is not None})

    def play_as(self, kingdom):
        """Plays as another kingdom, by id or name, from here on: a cheat."""
        self.ask("play_as", kingdom=kingdom)
        self.kingdom, self.stood = self._seen()["kingdom"], {}

    def record(self, file=None):
        """How many steps the match has played and its hash, which runs
        that have played out the same way share; given a file, also keeps
        the match so far there as a film for tgserver."""
        return self.mcp.ask("record", **({"file": str(file)} if file else {}))

    def wait(self, seconds=None, until=None):
        """Plays on for seconds of game time, or until what's named comes
        about, as play_on reads it, within seconds (WAIT_LIMIT if not
        given), failing if it doesn't. Answers with the game time."""
        if seconds is None and until is None:
            raise Failed("wait takes seconds, until or both")
        if until is None:
            return self.ask("advance", seconds=float(seconds))["time"]
        limit = WAIT_LIMIT if seconds is None else float(seconds)
        played = self.ask("play_on", at_most=limit, until=until)
        if not any(s["why"] in ("until", "over") for s in played["stopped"]):
            raise Failed(f"not {until} within {limit:g} game seconds")
        return played["to"]

    def now(self):
        """The game time, in seconds."""
        return self._seen()["time"]

    def check(self):
        """Raises Ended once the mission is over, its time is up or a unit
        is stuck."""
        if self.ended:
            raise Ended(self.ended)
        try:
            outcome = self.mcp.ask("outcome")
        except Failed as e:
            # At the menus, there's no mission to end.
            if e.kind == "not_in_match":
                return
            raise
        over = outcome["over"]
        at = self.now()
        if not over and not (self.limit and at >= self.limit):
            stuck = self._stuck()
            if stuck:
                self._end("stuck:\n" + "\n".join(stuck), at)
            return
        said = ", ".join(f'"{k["name"]}" ({k["id"]}) {k["outcome"]}' for k in outcome["kingdoms"])
        won = over and any(k["id"] == getattr(self, "kingdom", None) and k["outcome"] == "won"
                           for k in outcome["kingdoms"])
        self._end(f"match over: {said}" if over else f"out of time: {said}", at, won, over)

    def _end(self, outcome, at, won=False, over=False):
        """Ends the mission, saying how, and whether the match itself is
        over, rather than given up on."""
        self.ended = {"outcome": outcome, "won": won, "time": at, "over": over}
        raise Ended(self.ended)

    def debriefing(self, file):
        """Leaves a match that's over for its debriefing and saves it to a
        PNG file, as `debrief` does."""
        debrief(self.mcp, file, self.poll)

    def close(self, leave=None):
        """Quits the game, leaving what to look into a match with, unless
        told not to: by default, if it wasn't won."""
        mcp = self.__dict__.get("mcp")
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
                x, y = thing["at"]
                stuck.append(f'{thing["template"]} {thing["id"]} moving at {x:.1f} '
                             f'{y:.1f} since {since:.1f} without leaving it')
        self.stood = stood
        return stuck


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


def serve(match, lines, out):
    """Answers requests, a JSON object a line, until the mission ends or
    they do."""
    for line in lines:
        if not line.strip():
            continue
        try:
            asked = json.loads(line)
            name = asked.pop("request", None)
            if not isinstance(name, str):
                raise Failed("a request names a tool in request")
            answer = {"answer": match.look(**asked) if name == "look" else match.ask(name, **asked)}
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
