#!/usr/bin/env python3
"""Times a battle, for comparing how fast the game plays and draws before
and after a change: the match on this project's bench map, whose own
triggers send two armies at each other as it loads and end it at a set
time, so every run plays the same battle. It plays in a window in real
time and prints how fast frames came and how long ticks took, from the
file the game's --perf kept.

    tools/bench.py DATA [SECONDS] [--tracy]

It plays to the match's end, or only SECONDS of game time if given. With
--tracy, it plays a build for Tracy while Tracy's tracy-capture records
it into target/bench.tracy, then lists the slowest frames and what took
most of each, from tools/slowest_frames.py. Both Tracy tools come with
the profiler, which has to be the version the game's tracy-client pairs
with.
"""

import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

import play

# The bench map, by the name the game finds it by among this project's
# data, `data/aa/Maps/Bench`, where its description says how it's made.
MAP = "bench"

# How many of the slowest parts of a tick the summary lists.
SLOWEST = 10

# Real seconds between asking whether the match is over, which is as long
# as it might play on past its end.
POLL = 1

TRACE = play.ROOT / "target/bench.tracy"


def took(values):
    """The mean and worst of some times in milliseconds, in words."""
    return f"mean {statistics.fmean(values):.2f} ms, worst {max(values):.2f} ms"


def rates(frames_ms):
    """How fast frames came, in frames a second: on average, at the slowest
    and quickest frame, and over the slowest 1% of frames."""
    ordered = sorted(frames_ms, reverse=True)
    slowest = ordered[:max(1, len(ordered) // 100)]
    return (f"mean {1000 * len(ordered) / sum(ordered):.1f} fps, "
            f"min {1000 / ordered[0]:.1f}, max {1000 / ordered[-1]:.1f}, "
            f"1% low {1000 * len(slowest) / sum(slowest):.1f}")


def summary(lines, last):
    """Says how long the frames in a --perf file's lines took, and the
    ticks up to a step, for each copy of the match."""
    rows = [json.loads(line) for line in lines if line.strip()]
    ticks = [r for r in rows if "copy" in r and r["steps"] <= last]
    out = []
    begun = [r["frame"] for r in ticks if "frame" in r]
    if begun:
        # A frame has a line for each tick it played, or one of its own.
        seen = {r["frame"]: r for r in rows
                if min(begun) <= r.get("frame", -1) <= max(begun)}
        if seen:
            counts = [min(f["frame_ticks"], 3) for f in seen.values()]
            spread = ", ".join(f"{n} {counts.count(i)}"
                               for i, n in enumerate(["none", "1", "2", "3+"]))
            most = max(f["frame_ticks"] for f in seen.values())
            times = [f["frame_ms"] for f in seen.values()]
            out.append(f"frames: {len(seen)}, {rates(times)}")
            out.append(f"  {took(times)}; ticks a frame: {spread} (most {most})")
    for copy in dict.fromkeys(r["copy"] for r in ticks):
        mine = [r for r in ticks if r["copy"] == copy]
        line = f"{copy}'s copy: {len(mine)} ticks, {took([r['tick_ms'] for r in mine])}"
        # Computer players think in whichever copy runs them.
        thinking = [r["thinking_ms"] for r in mine]
        if any(thinking):
            line += f"; computer players {took(thinking)}"
        out.append(line)
        parts = {}
        for r in mine:
            for part, ms in r["parts"].items():
                parts.setdefault(part, []).append(ms)
        whole = sum(r["tick_ms"] for r in mine) or 1
        for part, times in sorted(parts.items(), key=lambda p: -sum(p[1]))[:SLOWEST]:
            out.append(f"  {part}: {took(times)}, {100 * sum(times) / whole:.0f}%")
    return "\n".join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("data")
    parser.add_argument("seconds", type=float, nargs="?")
    parser.add_argument("--tracy", action="store_true", help="record it with Tracy")
    args = parser.parse_args()
    scratch = tempfile.mkdtemp(prefix="bench-")
    perf = os.path.join(scratch, "perf.jsonl")
    capture, log = None, os.path.join(scratch, "capture.log")
    if args.tracy:
        if not shutil.which("tracy-capture"):
            sys.exit("bench.py: --tracy needs Tracy's tracy-capture")
        TRACE.parent.mkdir(exist_ok=True)
        TRACE.unlink(missing_ok=True)
    try:
        match = play.Match(MAP, data=os.path.abspath(args.data), seed=1, realtime=True,
                           headless=False, features=["tracy"] if args.tracy else [],
                           args=["--perf", perf])
        if args.tracy:
            # Connecting before the game is listening fails its handshake.
            # The game keeps what it records until this connects, and this
            # finishes writing once the game has gone.
            with open(log, "w") as out:
                capture = subprocess.Popen(["tracy-capture", "-o", TRACE, "-f"],
                                           stdout=out, stderr=subprocess.STDOUT)
        try:
            # The match plays on past its end, which isn't timed.
            while "outcome" not in (seen := match.look()):
                if args.seconds is not None and seen["time"] >= args.seconds:
                    break
                time.sleep(POLL)
            last = match.record()["steps"]
        except (play.Failed, play.Ended):
            match.close()
            raise
        match.close(leave=False)
        if capture:
            capture.wait()
            capture = None
            if not TRACE.exists():
                with open(log) as f:
                    sys.exit(f"bench.py: tracy-capture kept no trace:\n{f.read()}")
        with open(perf) as f:
            lines = f.readlines()
    except (play.Failed, play.Ended) as e:
        sys.exit(f"bench.py: {e}")
    finally:
        if capture:
            capture.kill()
        shutil.rmtree(scratch, ignore_errors=True)
    print(summary(lines, last))
    if args.tracy:
        sys.stdout.flush()
        subprocess.run([sys.executable, "-I", play.ROOT / "tools/slowest_frames.py", TRACE])


if __name__ == "__main__":
    main()
