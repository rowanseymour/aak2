"""Works out how a run's time went, from what the game kept of it: the
playtester's calls and how long each frame and tick took.

The calls say when things happened in game time alone. The frames say how
that passed in real time, since their lengths add up to it and each says
which ticks it played, so together they tell a match paused to think from
one playing, and from a game that couldn't keep up.
"""

import bisect
import json
import re
import statistics
from collections import Counter

# Ticks in a second of game time.
TICKS = 16
# Real seconds without a tick that make a pause, rather than a frame or two
# that came between ticks.
PAUSE = 0.5
# Milliseconds a frame takes for it to be a dip, and real seconds of better
# frames that end one.
DIP, RECOVERED = 100, 2
# How many frames after a tick the frame it held up can be: a frame's length is
# measured as the next begins, or the one after when drawing runs alongside.
LAG = 2
# How many of the worst dips, the longest waits and so on are listed.
LISTED = 8
# Game seconds without an objective moving on that are worth asking about.
STUCK = 120
# How many times the frame rate is worked out over a run, for drawing it.
POINTS = 240
# The count some objectives end with, such as "(2/5 destroyed)".
COUNT = re.compile(r"\(\d+/\d+[^)]*\)")
# Kinds of message that say how the fight is going, by which way.
WENT = {"company_positive": "good", "building_captured": "good", "kingdom_defeated": "good",
        "company_destroyed": "bad", "building_destroyed": "bad"}


class Clock:
    """A run's frames, and what they say of when in real time, in seconds
    from the first of them, each moment of the match came. With no frames,
    real time is taken to be the match's."""

    def __init__(self, lines=()):
        self.frames = []
        self.ticks = []
        for line in lines:
            if not line.strip():
                continue
            try:
                row = json.loads(line)
            except ValueError:
                # Cut short, by a game that ended as it wrote it.
                continue
            if "frame" in row and (not self.frames or row["frame"] != self.frames[-1]["n"]):
                begun = self.frames[-1]["to"] if self.frames else 0
                self.frames.append({"n": row["frame"], "ms": row["frame_ms"],
                                    "played": row["frame_ticks"], "from": begun,
                                    "to": begun + row["frame_ms"] / 1000, "ticks": []})
            if "copy" in row:
                self.ticks.append(row)
                if "frame" in row:
                    self.frames[-1]["ticks"].append(row)
        self.numbers = {f["n"]: i for i, f in enumerate(self.frames)}
        played = [(t["steps"] / TICKS, f["to"]) for f in self.frames for t in f["ticks"]
                  if t["copy"] == "game"]
        self.game = [g for g, _ in played]
        self.came = [r for _, r in played]
        self.pauses = self._pauses()

    def __bool__(self):
        return bool(self.game)

    def _pauses(self):
        """The spans of real time in which no tick was played."""
        spans, begun = [], None
        for frame in self.frames:
            if not frame["played"]:
                begun = frame["from"] if begun is None else begun
            elif begun is not None:
                spans.append((begun, frame["from"]))
                begun = None
        if begun is not None:
            spans.append((begun, self.frames[-1]["to"]))
        return [(a, b) for a, b in spans if b - a >= PAUSE]

    def real(self, game):
        """When a moment of game time came."""
        if not self:
            return game
        return self.came[min(bisect.bisect_left(self.game, game), len(self.game) - 1)]

    def at(self, real):
        """The game time at a moment of real time."""
        if not self:
            return real
        n = bisect.bisect_right(self.came, real)
        return self.game[n - 1] if n else 0

    def paused(self, a, b):
        """How much of a span of real time the match was paused for."""
        return sum(max(0, min(b, to) - max(a, begun)) for begun, to in self.pauses)


def placed(surveys, clock, saved):
    """When in real time each survey was taken, by its number. One taken
    some way into a pause has the game time of the pause's start, so when
    its screenshot was `saved` places it, if that's within the pause."""
    came = {n: clock.real(s["time"]) for n, s in surveys.items() if "time" in s}
    if clock and (known := [saved[n] - came[n] for n in came if n in saved]):
        began = statistics.median(known)
        for n in came:
            ends = next((to for a, to in clock.pauses if a - 1 <= came[n] <= to), None)
            if ends and n in saved:
                came[n] = min(max(came[n], saved[n] - began), ends)
    last = 0
    for n in sorted(surveys):
        # A debriefing doesn't say the time.
        last = came[n] = max(last, came.get(n, clock.frames[-1]["to"] if clock else last))
    return came


def words(order):
    """An order in a few words."""
    said = [str(order[k]) for k in ("do", "op", "what") if order.get(k)]
    if order.get("things"):
        said.append(f"by {len(order['things'])}" if len(order["things"]) > 1
                    else f"by {order['things'][0]}")
    if order.get("at") is not None:
        said.append(f"at {order['at']}")
    return " ".join(said)


def asked_for(call):
    """What a call asked for, a part at a time, each in words with why it was
    refused, or None."""
    asked, answer = call["asked"] or {}, call["answer"]
    if not answer or "refused" in answer:
        refused = (answer or {}).get("refused", {"error": "no answer"})
        return [{"asked": call["tool"], "refused": why(refused)}]
    done = answer.get("ok")
    if call["tool"] != "command" or not isinstance(done, dict):
        given = ", ".join(f"{k} {v}" for k, v in asked.items() if k != "why")
        return [{"asked": f"{call['tool']} {given}".strip(), "refused": None}]
    parts = []
    for key, answers in (("orders", "orders"), ("explain", "explained")):
        for order, came in zip(asked.get(key) or [], done.get(answers) or []):
            said = words(order) if isinstance(order, dict) else str(order)
            parts.append((f"explain {said}" if key == "explain" else said, came))
    for key in ("special", "camera", "skip_scene"):
        if isinstance(done.get(key), dict):
            given = asked.get(key)
            said = words(given) if key == "special" and isinstance(given, dict) else ""
            parts.append((f"{key.replace('_', ' ')} {said}".strip(), done[key]))
    return [{"asked": said, "refused": why(came["refused"]) if "refused" in came else None}
            for said, came in parts]


def why(refused):
    """A refusal in words."""
    if not isinstance(refused, dict):
        return str(refused)
    rest = {k: v for k, v in refused.items() if k not in ("error", "why")}
    said = refused.get("why") or ", ".join(f"{k} {v}" for k, v in rest.items())
    kind = str(refused.get("error", "refused")).replace("_", " ")
    return f"{kind}: {said}" if said else kind


def rounds(called, came):
    """The run a survey at a time: each with what was asked for after it, and
    the speed it played at, the slowest if that changed as it played, so that
    a change isn't taken for the game falling behind."""
    out, still = [], False
    for call in called:
        if call["tool"] == "survey":
            seen = (call["answer"] or {}).get("ok")
            if seen and "survey" in seen:
                out.append({"survey": seen["survey"], "time": seen.get("time"),
                            "real": came[seen["survey"]], "speed": seen.get("speed", 1),
                            "heard": seen.get("heard", []), "did": [], "why": []})
                still = seen.get("paused", False)
        elif out and call["tool"] == "pause":
            still = (call["asked"] or {}).get("state", True)
        elif out:
            out[-1]["did"] += asked_for(call)
            if (call["asked"] or {}).get("why"):
                out[-1]["why"].append(str(call["asked"]["why"]))
            if call["tool"] == "speed" and "ok" in (call["answer"] or {}):
                speed = call["answer"]["ok"]["speed"]
                out[-1]["speed"] = speed if still else min(speed, out[-1]["speed"])
            if call["tool"] == "command" and "ok" in (call["answer"] or {}):
                still = still and (call["asked"] or {}).get("resume") is False
    return out


def objectives(played, clock):
    """Each objective the screen named, with when it was given, when it moved
    on and when it was settled, in game time. A map that counts one up can do
    it by giving another in its place, so those whose words differ only in
    their count are one."""
    found = {}
    for look in played:
        for heard in look["heard"]:
            if heard.get("event") != "objective":
                continue
            one = found.setdefault(COUNT.sub("", heard["text"]).strip(), {
                "names": [], "secondary": bool(heard.get("secondary")),
                "given": heard["at"], "moved": [], "settled": None})
            if heard["name"] not in one["names"]:
                one["names"].append(heard["name"])
            if one["given"] != heard["at"]:
                one["moved"].append(heard["at"])
            one["text"], one["standing"] = heard["text"], heard["standing"]
            one["settled"] = None if heard["standing"] == "active" else heard["at"]
    for one in found.values():
        one["given_real"] = clock.real(one["given"])
        one["moved_real"] = [clock.real(at) for at in one["moved"]]
        one["settled_real"] = None if one["settled"] is None else clock.real(one["settled"])
    return list(found.values())


def told(played, clock):
    """What the screen said of the fight, and orders refused, as they came."""
    events = []
    for look in played:
        for heard in look["heard"]:
            if heard.get("kind") in WENT:
                events.append({"real": clock.real(heard["at"]), "time": heard["at"],
                               "went": WENT[heard["kind"]], "text": heard["text"],
                               "survey": look["survey"]})
        for did in look["did"]:
            if did["refused"]:
                events.append({"real": look["real"], "time": look["time"], "went": "refused",
                               "text": f"{did['asked']}: {did['refused']}",
                               "survey": look["survey"]})
    return sorted(events, key=lambda e: e["real"])


def spent(played, clock):
    """Where a run's real time went, up to its last survey: what it was
    paused for, what the match needed to play at its speed, and what it took
    beyond that, with how each round's went."""
    if not clock or not played:
        return None
    end = played[-1]["real"]
    turns = []
    for look, to in zip(played, [r["real"] for r in played[1:]]):
        a = look["real"]
        paused = clock.paused(a, to)
        game = clock.at(to) - clock.at(a)
        playing = to - a - paused
        turns.append({"survey": look["survey"], "from": a, "to": to, "paused": paused,
                      "playing": playing, "game": game,
                      "behind": max(0, playing - game / (look["speed"] or 1)),
                      "speed": look["speed"]})
    first = played[0]["real"]
    paused = clock.paused(0, end)
    # What came before the first survey is played at the usual speed.
    behind = sum(t["behind"] for t in turns) + max(
        0, first - clock.paused(0, first) - clock.at(first))
    return {"real": end, "game": clock.at(end), "paused": paused, "behind": behind,
            "playing": end - paused - behind, "turns": turns,
            "pauses": [[a, min(b, end)] for a, b in clock.pauses if a < end]}


def lost(played, took, aims):
    """Where a run lost time, for whoever judges it to say why: the longest
    pauses, the rounds the game fell furthest behind in, quiet stretches
    that could have been played faster, orders refused over and over and
    stretches in which no objective moved on."""
    found = []
    by_survey = {r["survey"]: n for n, r in enumerate(played)}

    def add(kind, seconds, first, last, text):
        found.append({"kind": kind, "seconds": round(seconds, 1), "from_survey": first,
                      "to_survey": last, "text": text})

    if took:
        turns = took["turns"]
        for turn in sorted(turns, key=lambda t: -t["paused"])[:LISTED // 2]:
            if turn["paused"] >= 20:
                add("thinking", turn["paused"], turn["survey"], turn["survey"] + 1,
                    "Paused to think")
        for turn in sorted(turns, key=lambda t: -t["behind"])[:LISTED // 2]:
            if turn["behind"] >= 2:
                add("slow", turn["behind"], turn["survey"], turn["survey"] + 1,
                    f"{turn['playing']:.0f} s to play {turn['game']:.0f} s of the match "
                    f"at speed {turn['speed']:g}")
        quiet = []
        for turn, after in zip(turns, played[1:]):
            still = not after["heard"] and turn["speed"] <= 1 and turn["playing"] >= 5
            if still and quiet and quiet[-1][-1]["to"] == turn["from"]:
                quiet[-1].append(turn)
            elif still:
                quiet.append([turn])
        def kept_up(stretch):
            return sum(t["playing"] - t["behind"] for t in stretch)

        for stretch in sorted(quiet, key=kept_up, reverse=True)[:LISTED // 2]:
            playing = kept_up(stretch)
            if playing >= 20:
                add("quiet", playing, stretch[0]["survey"], stretch[-1]["survey"] + 1,
                    "Nothing was said on screen, at speed 1")
    again = {}
    for look in played:
        for did in look["did"]:
            if did["refused"]:
                key = did["asked"].split(" by ")[0].split(" at ")[0], did["refused"].split(":")[0]
                again.setdefault(key, []).append(look["survey"])
    for (asked, refused), at in sorted(again.items(), key=lambda a: -len(a[1])):
        if len(at) >= 3:
            a, b = by_survey[at[0]], min(by_survey[at[-1]] + 1, len(played) - 1)
            add("refused", played[b]["real"] - played[a]["real"], at[0], at[-1],
                f"{asked} refused {len(at)} times: {refused}")
    timed = [r for r in played if r["time"] is not None]
    if timed and aims:
        moved = {t for o in aims for t in [o["given"], *o["moved"], o["settled"]] if t is not None}
        marks = sorted({0, *moved, timed[-1]["time"]})
        gaps = sorted(((b - a, a, b) for a, b in zip(marks, marks[1:])), reverse=True)
        for gap, a, b in gaps[:LISTED // 2]:
            if gap >= STUCK:
                within = [r for r in timed if a <= r["time"] <= b] or timed[-1:]
                add("no progress", gap, within[0]["survey"], within[-1]["survey"],
                    f"No objective moved on from {a:.0f} to {b:.0f} game seconds")
    return found


def took(values):
    """How long some ticks or frames took, in milliseconds."""
    ordered = sorted(values)
    return {"count": len(ordered), "mean": statistics.fmean(ordered),
            "median": statistics.median(ordered),
            "p99": ordered[min(len(ordered) - 1, len(ordered) * 99 // 100)],
            "worst": ordered[-1]}


def slowest_part(ticks):
    """The part of some ticks that took longest, and how long."""
    parts = Counter()
    for tick in ticks:
        parts.update(tick["parts"])
        parts["computer players"] += tick.get("thinking_ms", 0)
    return parts.most_common(1)[0] if parts else (None, 0)


def held_up(clock, frame):
    """The most any frame that could have made this one long spent on ticks,
    in both copies of the match, with the part of them that took longest."""
    n = clock.numbers[frame["n"]]
    near = clock.frames[max(0, n - LAG):n + 1]
    ticks = max((f["ticks"] for f in near), key=lambda ts: sum(t["tick_ms"] for t in ts))
    return sum(t["tick_ms"] for t in ticks), slowest_part(ticks)[0]


def dips(clock, playing):
    """Stretches of slow frames while the match played, worst first, each
    with the part of a tick that held its worst frame up, if ticks did."""
    groups = []
    for frame in playing:
        if frame["ms"] < DIP:
            continue
        if groups and frame["from"] - groups[-1][-1]["to"] <= RECOVERED:
            groups[-1].append(frame)
        else:
            groups.append([frame])
    out = []
    for slow in groups:
        worst = max(slow, key=lambda f: f["ms"])
        ms, part = held_up(clock, worst)
        out.append({"real": slow[0]["from"], "time": clock.at(slow[0]["to"]),
                    "seconds": slow[-1]["to"] - slow[0]["from"], "frames": len(slow),
                    "slow_ms": sum(f["ms"] for f in slow), "worst_ms": worst["ms"],
                    "ticks_ms": ms, "part": part if ms >= worst["ms"] / 2 else None})
    return sorted(out, key=lambda d: -d["slow_ms"])


def performance(clock):
    """How the game ran while the match played: its frame rate, over the run
    and through it, its dips, and how long its ticks and their parts took."""
    if not clock:
        return None
    ends = [to for _, to in clock.pauses]
    begins = [a for a, _ in clock.pauses]

    def in_pause(frame):
        n = bisect.bisect_right(begins, frame["from"] + 1e-6) - 1
        return n >= 0 and frame["to"] <= ends[n] + 1e-6

    playing = [f for f in clock.frames if not in_pause(f)]
    whole = clock.frames[-1]["to"]
    width = max(whole / POINTS, 1)
    buckets = {}
    for frame in playing:
        buckets.setdefault(int(frame["from"] / width), []).append(frame)
    series = [{"real": (n + 0.5) * width, "fps": 1000 * len(fs) / sum(f["ms"] for f in fs),
               "worst_ms": max(f["ms"] for f in fs)} for n, fs in sorted(buckets.items())]
    lengths = [f["ms"] for f in playing]
    slowest = sorted(lengths, reverse=True)[:max(1, len(lengths) // 100)]
    copies = {}
    for copy in dict.fromkeys(t["copy"] for t in clock.ticks):
        mine = [t for t in clock.ticks if t["copy"] == copy]
        parts, worst = Counter(), Counter()
        for tick in mine:
            parts.update(tick["parts"])
            for part, ms in tick["parts"].items():
                worst[part] = max(worst[part], ms)
        total = sum(t["tick_ms"] for t in mine) or 1
        copies[copy] = {**took([t["tick_ms"] for t in mine]),
                        "over": sum(t["tick_ms"] > 1000 / TICKS for t in mine),
                        "parts": [{"part": p, "mean": ms / len(mine), "worst": worst[p],
                                   "share": ms / total}
                                  for p, ms in parts.most_common(LISTED)]}
    found = dips(clock, playing)
    return {"fps": {"mean": 1000 * len(lengths) / sum(lengths),
                    "median": 1000 / statistics.median(lengths),
                    "low": 1000 * len(slowest) / sum(slowest)},
            "frames": took(lengths), "series": series, "width": width,
            "dip_ms": DIP, "dip_count": len(found), "dips": found[:LISTED],
            "budget_ms": 1000 / TICKS, "ticks": copies}


def analysed(called, frames, saved):
    """All of a run's analysis, from its calls, the lines the game kept of
    its frames and when each survey's screenshot was saved."""
    clock = Clock(frames)
    seen = [(c["answer"] or {}).get("ok") for c in called if c["tool"] == "survey"]
    surveys = {s["survey"]: s for s in seen if s and "survey" in s}
    played = rounds(called, placed(surveys, clock, saved))
    aims, took_ = objectives(played, clock), spent(played, clock)
    return {"timeline": {"clock": "real" if clock else "game", "spent": took_,
                         "objectives": aims, "events": told(played, clock),
                         "lost": lost(played, took_, aims), "rounds": played},
            "perf": performance(clock)}
