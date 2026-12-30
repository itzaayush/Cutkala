"""How smoothly does Cutkala play, scrub and export this footage?

Usage: python playback.py <config> [scenario ...]
  laptop   all cores, NVIDIA graphics
  builtin  all cores, built-in Intel graphics and Windows' own decoder: like a PC without an NVIDIA card
  m2nv     M2-like cores (4 fast + 4 small), NVIDIA graphics (stronger than an M2)
  m2intel  M2-like cores, Intel graphics (weaker than an M2)
Put the word "scrub" before the scenarios to only scrub.

Set CUTKALA_SAMPLES to the folder with the test clips, and CUTKALA_APP to test another build.
"""

import json
import math
import os
import random
import statistics
import sys
import time

from driver import M2_LIKE_AFFINITY, App

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SAMPLES = os.environ.get("CUTKALA_SAMPLES", os.path.join(os.path.dirname(REPO), "samples"))
EXE = os.environ.get("CUTKALA_APP", os.path.join(REPO, "target", "release", "cutkala" + (".exe" if os.name == "nt" else "")))
OUT = os.path.join(REPO, "target", "measurements")
LUT = os.path.join(SAMPLES, "luts", "DJI Action 6 D-LogM to Rec709.cube")
DV60 = os.path.join(SAMPLES, "Test Jellyfin 4K DV P8.4.mp4")
A60 = os.path.join(SAMPLES, "imitation Action6 4K60 10bit 100M.mp4")
A120 = os.path.join(SAMPLES, "imitation Action6 4K120 10bit 110M.mp4")
# H.264 copies of the same footage: Windows can hardware-decode these, as a Mac does with HEVC
H60 = os.path.join(SAMPLES, "standin 4K60 H264.mp4")
HLG = os.path.join(SAMPLES, "standin 4K60 HLG H264.mp4")
H120 = os.path.join(SAMPLES, "standin 4K120 H264.mp4")
PHONE = os.path.join(SAMPLES, "imitation phone H265 4K60 8bit.mp4")

# Every part of Color Grading after the LUT
GRADE = {
    "exposure": 0.3, "sharpen": 20.0, "vignette_amount": -1.5,
    "curve_luma": [[0.0, 0.02], [0.3, 0.25], [0.7, 0.78], [1.0, 0.98]], "hue_vs_sat": [[0.1, 0.7], [0.6, 0.4]],
    "wheel_shadows": [-0.2, 0.1], "wheel_highlights": [0.2, -0.1],
    "hsl_on": True, "hsl_hue": 30.0, "hsl_hue_range": 60.0, "hsl_sat": 130.0, "hsl_denoise": 30.0, "hsl_blur": 20.0,
}

CONFIGS = {
    "laptop": dict(env={}, affinity=None),
    "builtin": dict(env={"WGPU_POWER_PREF": "low", "CUTKALA_DECODER": "system"}, affinity=None),
    "m2nv": dict(env={"RAYON_NUM_THREADS": "8"}, affinity=M2_LIKE_AFFINITY),
    "m2intel": dict(env={"RAYON_NUM_THREADS": "8", "WGPU_POWER_PREF": "low"}, affinity=M2_LIKE_AFFINITY),
}

SCENARIOS = {
    # name: (list of (file, LUT, or "graded" for all of Color Grading), clip speed %, preview resolution)
    "4K60 plain": ([(H60, False)], 100, "1/2"),
    "4K60 LUT": ([(H60, True)], 100, "1/2"),
    "4K60 LUT full": ([(H60, True)], 100, "Full"),
    "HDR phone plain": ([(HLG, False)], 100, "1/2"),
    "HDR phone LUT": ([(HLG, True)], 100, "1/2"),
    "4K120 plain": ([(H120, False)], 100, "1/2"),
    "4K120 LUT": ([(H120, True)], 100, "1/2"),
    "4K120 slow 25% LUT": ([(H120, True)], 25, "1/2"),
    "3 layers plain": ([(H60, False), (HLG, False), (H60, False)], 100, "1/2"),
    "3 layers LUT": ([(H60, True), (HLG, True), (H60, True)], 100, "1/2"),
    "H.265 phone plain": ([(PHONE, False)], 100, "1/2"),
    "H.265 phone LUT": ([(PHONE, True)], 100, "1/2"),
    "H.265 phone graded": ([(PHONE, "graded")], 100, "1/2"),
    "H.265 action LUT": ([(A60, True)], 100, "1/2"),
    "Dolby Vision LUT": ([(DV60, True)], 100, "1/2"),
    "H.265 4K120 LUT": ([(A120, True)], 100, "1/2"),
}


def reel(app, layers, speed):
    app.cmd("file.newProject", {"name": "perf"})
    app.cmd("file.newSequence", {"name": "Reel", "width": 1080, "height": 1920, "fps": 30, "video": 4, "audio": 2})
    for i, (path, lut) in enumerate(layers):
        item = app.cmd("file.import", {"paths": [path]})["items"][0]
        placed = app.cmd("timeline.place", {"item": item, "track": f"V{i + 1}", "seconds": 0, "audio": False})
        clip = placed["clips"][0]
        app.cmd("clip.fillFrame", {"clips": [clip]})
        if i:
            app.cmd("effects.setParam", {"clip": clip, "effect": "motion", "param": "scale", "value": 30.0})
        if speed != 100:
            app.cmd("clip.speedDuration", {"clips": [clip], "speed": speed, "ripple": True})
        if lut:
            app.cmd("lumetri.setInputLut", {"clip": clip, "path": LUT})
        if lut == "graded":
            for param, value in GRADE.items():
                app.cmd("effects.setParam", {"clip": clip, "effect": "lumetri", "param": param, "value": value})


def play(app, name, seconds=9):
    layers, speed, res = SCENARIOS[name]
    reel(app, layers, speed)
    app.call("ui.set", {"playbackRes": res})
    app.cmd("playhead.set", {"seconds": 0})
    time.sleep(2.5)
    a, t0 = app.stats(), time.time()
    app.call("ui.playback", {"action": "play"})
    seen = set()
    while time.time() - t0 < seconds:
        seen.add(app.stats()["monitor"]["frame"])
        time.sleep(0.015)
    b, wall = app.stats(), time.time() - t0
    mem = app.memory_mb()
    app.call("ui.playback", {"action": "stop"})
    d = lambda *k: _get(b, k) - _get(a, k)
    shown, dropped = b["playback"]["shown"], b["playback"]["dropped"]
    hw, sw = d("decode", "hardware", "frames"), d("decode", "hardware", "softwareFrames")
    return {
        "scenario": name,
        "shown": shown,
        "dropped": dropped,
        "smooth %": round(100 * shown / max(1, shown + dropped), 1),
        "pictures per second": round(len(seen - {None}) / wall, 1),
        "cores busy": round(d("process", "cpuS") / wall, 1),
        "render ms": round(b["frames"]["renderMs"]["p50"], 1),
        "decode ms": round(b["frames"]["decodeMs"]["p50"], 1),
        "hw frames": hw,
        "sw frames": sw,
        "decoded per shown": round((hw + sw) / max(1, shown), 1),
        "memory MB": mem,
        "audio gaps": d("playback", "audio", "underruns"),
        "resolution": b["playback"]["resolution"],
    }


def _get(o, keys):
    for k in keys:
        o = o[k]
    return o


NEAR = 7  # frames: a quarter of a second


def scrub(app, name, jumps=40, moves=240):
    """Jump about, then drag: how long until a picture for the new spot, and until its exact frame?"""
    layers, speed, res = SCENARIOS[name]
    reel(app, layers, speed)
    app.call("ui.set", {"playbackRes": res})
    deadline = time.time() + 30
    while _strips(app)["waiting"] and time.time() < deadline:
        time.sleep(0.1)
    time.sleep(1)
    rng, first, exact, late = random.Random(7), [], [], 0
    for _ in range(jumps):
        frame, seen = rng.randrange(0, 12 * 30), None
        t = time.time()
        app.cmd("playhead.set", {"frame": frame})
        while time.time() - t < 6:
            m = app.stats()["monitor"]
            # an exact picture this near counts: the app keeps it, a strip picture can lie farther away
            if seen is None and (frame == m.get("stripFrame") or m["frame"] is not None and abs(m["frame"] - frame) <= NEAR):
                seen = time.time() - t
            if m["frame"] == frame:
                break
        else:
            late += 1
        exact.append((time.time() - t) * 1000)
        first.append((seen or 6) * 1000)
        time.sleep(0.25)
    # A drag: a new spot each display refresh. A move is answered once a picture for it, or for a later one, shows.
    asked, answered = [], {}
    for i in range(moves):
        frame = round((0.5 - 0.5 * math.cos(i / moves * 4 * math.pi)) * 11 * 30) + i % 2
        app.cmd("playhead.set", {"frame": frame})
        asked.append((time.time(), frame))
        m = app.stats()["monitor"]
        now = time.time()
        for j in range(i, -1, -1):
            if asked[j][1] == m.get("stripFrame") or m["frame"] is not None and abs(asked[j][1] - m["frame"]) <= NEAR:
                for k in range(j, -1, -1):
                    if k in answered:
                        break
                    answered[k] = (now - asked[k][0]) * 1000
                break
        time.sleep(max(0, asked[i][0] + 1 / 60 - time.time()))
    drag = [answered.get(i, 6000.0) for i in range(moves - 10)]
    pick = lambda v, q: round(sorted(v)[min(len(v) - 1, int(q * len(v)))])
    return {"scenario": name, "jumps": jumps, "picture median ms": pick(first, 0.5), "picture 95% ms": pick(first, 0.95),
            "exact median ms": pick(exact, 0.5), "exact 95% ms": pick(exact, 0.95), "never arrived": late,
            "drag picture median ms": pick(drag, 0.5), "drag picture 95% ms": pick(drag, 0.95), "strips": _strips(app)}


def _strips(app):
    return app.stats()["frames"].get("strips") or {"ready": 0, "waiting": 0}


def main():
    config, wanted = sys.argv[1], sys.argv[2:]
    only_scrub = wanted[:1] == ["scrub"]
    wanted = wanted[only_scrub:] or list(SCENARIOS)
    out = {"config": config, "playback": [], "scrub": []}
    app = App(EXE, os.path.join(OUT, "profile"), **CONFIGS[config])
    try:
        app.call("ui.resize", {"width": 1700, "height": 1000})
        for name in [] if only_scrub else wanted:
            try:
                r = play(app, name)
            except RuntimeError as e:
                r = {"scenario": name, "error": str(e)[:300]}
            out["playback"].append(r)
            print(json.dumps(r), flush=True)
        for name in ("4K60 plain", "4K60 LUT", "HDR phone LUT", "H.265 phone plain", "H.265 phone LUT"):
            if name in wanted:
                r = scrub(app, name)
                out["scrub"].append(r)
                print("scrub", json.dumps(r), flush=True)
    finally:
        app.close()
    with open(os.path.join(OUT, f"playback-{config}.json"), "w") as f:
        json.dump(out, f, indent=1)


if __name__ == "__main__":
    main()
