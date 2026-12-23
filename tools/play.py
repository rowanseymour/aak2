"""Starts a match with no window and talks to it through the game's own MCP,
for the scripts here.

The game folder comes from AA_INSTALL, or K2_INSTALL for K2.
"""

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Real seconds the game is given to answer a request before it's taken as hung.
ANSWER_WAIT = 600
# Real seconds the game is given to serve its MCP, and then to begin its match.
START_WAIT = 180
# The MCP protocol version asked for.
PROTOCOL = "2025-06-18"
# Real seconds a mission that's over is given to show its debriefing.
DEBRIEF_WAIT = 30
# How many lines of the game's log are shown when it doesn't start.
LOG_SHOWN = 20


class Failed(Exception):
    """A request that couldn't be done, saying why, with the kind of refusal
    if the game refused it."""

    def __init__(self, why, kind=None):
        super().__init__(why)
        self.kind = kind


class Closed(Failed):
    """The game is no use any more: ended, or not answering."""


class Mcp:
    """The MCP of a game running on this machine, over HTTP on the port
    `--mcp <port>` serves it on."""

    def __init__(self, port):
        self.url = f"http://127.0.0.1:{port}/mcp"
        # Straight to this machine, whatever proxy the environment names.
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.session = None
        self.asked = 0
        self._call("initialize", {"protocolVersion": PROTOCOL, "capabilities": {},
                                  "clientInfo": {"name": "play.py", "version": "1"}},
                   "initialize")
        self._post({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def ask(self, tool, **fields):
        """Calls a tool, answering with what it found, or failing on a
        refusal."""
        what = json.dumps({"request": tool, **fields})
        result = self._call("tools/call", {"name": tool, "arguments": fields}, what)
        got = result.get("structuredContent") or {}
        if "refused" in got:
            raise Failed(refusal(got["refused"]), got["refused"]["error"])
        if result.get("isError"):
            said = " ".join(c.get("text", "") for c in result.get("content", []))
            raise Failed(f"{tool}: {said}")
        return got.get("ok")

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
        """What a JSON-RPC request comes to."""
        self.asked += 1
        answer = self._post({"jsonrpc": "2.0", "id": self.asked, "method": method,
                             "params": params})
        if answer is None:
            raise Closed(f"the game didn't answer {what}")
        if "error" in answer:
            raise Failed(f"{what}: {answer['error'].get('message')}")
        return answer["result"]


def debrief(mcp, file):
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
            time.sleep(0.1)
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


def build(game):
    """Builds a game's program from this checkout, answering with where it is."""
    if subprocess.run(["cargo", "build", "--release", "--quiet", "-p", game],
                      cwd=ROOT, stdout=sys.stderr).returncode:
        raise Failed(f"couldn't build {game}")
    return ROOT / "target/release" / game


def start(map, game, port, dir, seed=1, hud="modern", args=()):
    """Builds a game and starts it on a map, paused, serving its MCP on a
    port in a session of its own, so it goes on once this script ends.
    Its options file and log go in dir. Answers with its pid."""
    data = os.environ.get(f"{game.upper()}_INSTALL")
    if not data:
        raise Failed(f"no game folder: set {game.upper()}_INSTALL")
    program = build(game)
    options, log = dir / "options.toml", dir / "game.log"
    options.write_text(f"hud = {json.dumps(hud)}\n")
    with open(log, "w") as logged:
        # It runs from the checkout's root.
        running = subprocess.Popen(
            [program, os.path.expanduser(data), map, "--seed", str(seed), "--headless",
             *args, "--mcp", str(port), "--options", options],
            cwd=ROOT, stdin=subprocess.DEVNULL, stdout=logged, stderr=logged,
            start_new_session=True)
    try:
        begun(running, port).ask("pause", state=True)
    except BaseException:
        running.kill()
        running.wait()
        # Without the lines saying what was asked, which waiting fills it with.
        lines = log.read_text(errors="replace").splitlines()
        shown = [line for line in lines if " drive: " not in line][-LOG_SHOWN:]
        print("\n  ".join([f"{log} ends:", *shown]), file=sys.stderr)
        raise
    return running.pid


def begun(running, port):
    """The MCP of a game just started, once its match has begun."""
    mcp = None
    until = time.monotonic() + START_WAIT
    while True:
        try:
            if mcp is None:
                mcp = Mcp(port)
                until = time.monotonic() + START_WAIT
            mcp.ask("record")
            return mcp
        except Failed as e:
            # Not serving yet, or not yet in the match, unless it has ended.
            if e.kind != "not_in_match" and not isinstance(e, Closed):
                raise
        if running.poll() is not None:
            raise Failed(f"the game ended before the match began ({running.returncode})")
        if time.monotonic() > until:
            raise Failed(f"the match didn't begin in {START_WAIT}s")
        time.sleep(0.2)


def came_out(seen):
    """How the match came out, as a survey says it, and whether the player
    won; None unless it's over."""
    if "debriefing" in seen:
        won = seen["debriefing"]["won"]
        return f"match over: {'won' if won else 'not won'}, by its debriefing", won
    sides = seen.get("outcome")
    if not sides:
        return None
    said = ", ".join(f'"{k["name"]}" ({k["id"]}) {k["outcome"]}' for k in sides)
    won = any(k["id"] == seen["kingdom"] and k["outcome"] == "won" for k in sides)
    return f"match over: {said}", won
