#!/usr/bin/env python3
"""Shoots a scene through the game's MCP, with its cheats, for
tools/screenshots.sh, which keeps it for the README or compares it.

    tools/screenshots.py PROGRAM DATA SCENE FILE.png

Run with no arguments, it lists the README's scenes, and with --compare,
those compared.
"""

import sys
import time

import play

# Real seconds a button is waited for, the menus laying out what a choice
# brings, or a map loading, before the press is given up on.
SHOWN_WITHIN = 120


def press(match, button):
    """Presses a button once it's on screen."""
    until = time.monotonic() + SHOWN_WITHIN
    while True:
        try:
            return match.press(button)
        except play.Failed as e:
            if e.kind != "missing" or time.monotonic() > until:
                raise
        time.sleep(0.5)


def stalingrad(match):
    match.skip_scene()
    match.select([2551])
    match.destroy_selected()
    match.mcp.ask("advance", seconds=1)
    match.select([2762])
    match.press("action.recruit")
    match.press("action.recruit.regiment-rus-tank-light")
    match.mcp.ask("advance", seconds=4)
    match.camera(at=[30, 423], zoom=0.55)


def normandy(match):
    match.skip_scene()
    flame = match.create("regiment_usa_infantry_flame", at=[334, 224])["id"]
    rifles = match.create("regiment_usa_infantry", at=[352, 226])["id"]
    match.select([flame, rifles])
    match.camera(at=[342, 230], zoom=0.6)
    match.mcp.ask("advance", seconds=3)


def el_alamein(match):
    match.skip_scene()
    heavy = match.create("regiment_gbr_tank_heavy", at=[340, 300])["id"]
    match.create("regiment_gbr_tank_medium", at=[348, 294])
    match.create("regiment_ger_tank_heavy", at=[330, 280], kingdom="kingdom_1")
    match.create("regiment_ger_halftrack_at", at=[342, 278], kingdom="kingdom_1")
    match.mcp.ask("advance", seconds=4)
    match.camera(at=[342, 289], zoom=0.6)
    match.select([heavy])
    return 2.65


def berlin_lobby(match):
    """Opens a custom game's lobby on Fall of Berlin."""
    for button in ("menu.new-game", "menu.custom", "lobby.scenario", "scenario.map.2v2-berlin",
                   "scenario.load"):
        press(match, button)


def berlin(match):
    """Japan's corps HQ just after commissioning an infantry division HQ."""
    berlin_lobby(match)
    # The side played.
    for button in ("lobby.side3.nation", "lobby.side3.nation.nation-jpn",
                   "lobby.side3.general", "lobby.side3.general.yamamoto", "lobby.launch",
                   "loading.continue"):
        press(match, button)
    match.begun()
    hq = next(t for t in match.look()["things"] if t["mine"] and t["template"] == "jpn_corps")
    match.select([hq["id"]])
    match.press("action.recruit")
    match.press("action.recruit.regiment-jpn-hq-infantry")
    match.mcp.ask("advance", seconds=34)
    x, y = hq["at"]
    match.camera(at=[x + 4, y + 4], zoom=0.5)


def pearl_harbor(match):
    match.skip_scene()
    match.camera(at=[312, 155], zoom=0.4, pitch=30)


def okinawa(match):
    match.skip_scene()
    match.camera(at=[215, 205], zoom=0.7)


def lobby(match):
    """Each side's nation, then the list of the first side's generals."""
    berlin_lobby(match)
    for side, nation in ((3, "ger"), (4, "jpn"), (1, "usa"), (2, "gbr")):
        press(match, f"lobby.side{side}.nation")
        press(match, f"lobby.side{side}.nation.nation-{nation}")
    press(match, "lobby.side3.general")


def k2_skirmish(match):
    """Three of the Drauga's companies meet two of the Gauri's."""
    for template, at in (("swordsman", [66, 318]), ("lancer", [72, 316]),
                         ("bowman", [62, 322])):
        match.create(f"company_{template}", at=at)
    for template, at in (("juggernaut", [72, 306]), ("pikeman", [78, 308])):
        match.create(f"company_{template}", at=at, kingdom="kingdom_1")
    match.mcp.ask("advance", seconds=4)
    match.camera(at=[68, 316], zoom=0.6)
    return 2.5


def gallery_camp(match):
    """The camp's HQs and other buildings."""
    match.mcp.ask("advance", seconds=1)
    match.camera(at=[41, 83], zoom=0.05)


def gallery_regiments(match):
    """The camp's regiments, one of them selected."""
    match.mcp.ask("advance", seconds=1)
    tank = next(t for t in match.look()["things"] if t["template"] == "regiment_usa_tank_medium")
    match.select([tank["id"]])
    match.camera(at=[66, 60], zoom=0.3)


def gallery_fight(match):
    match.mcp.ask("advance", seconds=4)
    match.camera(at=[160, 160], zoom=0.6)
    return 2.5


def nothing(match):
    pass


# Each scene's map, or None to start at the first menu, the HUD it's shot
# under, and what sets it up, which answers with how many seconds to play
# on in real time before the shot, for effects, which only play as frames
# are drawn. A K2 scene's name starts k2-.
SCENES = {
    "main-menu": (None, "modern", nothing),
    "stalingrad": ("allies03_stalingrad", "modern", stalingrad),
    "normandy": ("allies06_normandy", "modern", normandy),
    "el-alamein": ("allies01_el_alamein", "modern", el_alamein),
    "berlin": (None, "original", berlin),
    "pearl-harbor": ("axis12_hawaii", "modern", pearl_harbor),
    "okinawa": ("allies12_okinawa", "modern", okinawa),
    "lobby": (None, "modern", lobby),
    "k2-main-menu": (None, "modern", nothing),
    "k2-battleground": ("(1v1)Battleground", "modern", nothing),
    "k2-skirmish": ("(1v1)Battleground", "modern", k2_skirmish),
    "gallery-camp": ("gallery", "modern", gallery_camp),
    "gallery-regiments": ("gallery", "modern", gallery_regiments),
    "gallery-fight": ("gallery", "modern", gallery_fight),
}
# The README's fights that aren't compared, the gallery map's being in their
# place, and the scenes that are only compared.
README_ONLY = {"stalingrad", "normandy", "el-alamein"}
COMPARED_ONLY = {"gallery-camp", "gallery-regiments", "gallery-fight"}


def main():
    if sys.argv[1:] in ([], ["--compare"]):
        left_out = README_ONLY if sys.argv[1:] else COMPARED_ONLY
        print("\n".join(name for name in SCENES if name not in left_out))
        return
    if len(sys.argv) != 5 or sys.argv[3] not in SCENES:
        sys.exit(__doc__.strip())
    program, data, name, file = sys.argv[1:]
    map, hud, scene = SCENES[name]
    # Without subtitles, which a mission's opening scene leaves up once
    # skipped.
    try:
        match = play.Match(map, game="k2" if name.startswith("k2-") else "aa", data=data,
                           hud=hud, dev=True, program=program, options={"subtitles": False})
    except play.Failed as e:
        sys.exit(f"screenshots.py: {name}: {e}")
    try:
        seconds = scene(match)
        if seconds:
            match.mcp.ask("pause", state=False)
            time.sleep(seconds)
        match.screenshot(file)
    except (play.Failed, play.Ended) as e:
        match.close()
        sys.exit(f"screenshots.py: {name}: {e}")
    match.close(leave=False)


if __name__ == "__main__":
    main()
