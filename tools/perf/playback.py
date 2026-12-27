"""How smoothly does Cutkala play, scrub and export this footage?

Usage: python playback.py <config> [scenario ...]
  laptop   all cores, NVIDIA graphics
  m2nv     M2-like cores (4 fast + 4 small), NVIDIA graphics (stronger than an M2)
  m2intel  M2-like cores, Intel graphics (weaker than an M2)

Set CUTKALA_SAMPLES to the folder with the test clips, and CUTKALA_APP to test another build.
"""

import json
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

CONFIGS = {
    "laptop": dict(env={}, affinity=None),
    "m2nv": dict(env={"RAYON_NUM_THREADS": "8"}, affinity=M2_LIKE_AFFINITY),
    "m2intel": dict(env={"RAYON_NUM_THREADS": "8", "WGPU_POWER_PREF": "low"}, affinity=M2_LIKE_AFFINITY),
}

SCENARIOS = {
    # name: (list of (file, lut?), clip speed %, preview resolution)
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


def scrub(app, name, jumps=25):
    layers, speed, res = SCENARIOS[name]
    reel(app, layers, speed)
    app.call("ui.set", {"playbackRes": res})
    rng, waits, late = random.Random(7), [], 0
    for _ in range(jumps):
        frame = rng.randrange(0, 13 * 30)
        t = time.time()
        app.cmd("playhead.set", {"frame": frame})
        while time.time() - t < 6:
            m = app.stats()["monitor"]
            if m["frame"] == frame:
                break
        else:
            late += 1
        waits.append((time.time() - t) * 1000)
    waits.sort()
    pick = lambda q: round(waits[min(len(waits) - 1, int(q * len(waits)))])
    return {"scenario": name, "jumps": jumps, "median ms": pick(0.5), "95% ms": pick(0.95), "never arrived": late,
            "mean ms": round(statistics.mean(waits))}


def main():
    config, wanted = sys.argv[1], sys.argv[2:] or list(SCENARIOS)
    out = {"config": config, "playback": [], "scrub": []}
    app = App(EXE, os.path.join(OUT, "profile"), **CONFIGS[config])
    try:
        app.call("ui.resize", {"width": 1700, "height": 1000})
        for name in wanted:
            try:
                r = play(app, name)
            except RuntimeError as e:
                r = {"scenario": name, "error": str(e)[:300]}
            out["playback"].append(r)
            print(json.dumps(r), flush=True)
        for name in ("4K60 plain", "4K60 LUT", "HDR phone LUT"):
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
