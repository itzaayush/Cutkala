"""How long does one frame of Cutkala's interface take with a busy timeline?

Usage: python interface.py <config>    (the configs of playback.py)

Four video tracks and their sound, cut into more than 200 clips. Reads the app's own frame timing
log: `ui` is the drawing pass, `gap` tessellation, painting and the wait for the next refresh.
Set CUTKALA_HOLD to a number of seconds to keep playing, for a profiler.
"""

import json
import os
import re
import sys
import time

from driver import App
from playback import CONFIGS, EXE, OUT, PHONE

TICKS = 254_016_000_000


def busy(app):
    app.cmd("file.newProject", {"name": "busy"})
    app.cmd("file.newSequence", {"name": "Reel", "width": 1080, "height": 1920, "fps": 30, "video": 4, "audio": 4})
    item = app.cmd("file.import", {"paths": [PHONE]})["items"][0]
    for i in range(3, -1, -1):
        placed = app.cmd("timeline.place", {"item": item, "track": f"V{i + 1}", "seconds": 0, "audio": i < 2})
        app.cmd("clip.fillFrame", {"clips": placed["clips"][:1]})
        if i:
            app.cmd("effects.setParam", {"clip": placed["clips"][0], "effect": "opacity", "param": "opacity", "value": 0.0})
    for i in range(1, 36):
        app.cmd("sequence.addEditAllTracks", {"time": int(i * 0.3 * 30) * TICKS // 30})
    app.call("ui.set", {"playbackRes": "1/2"})


def main():
    config = CONFIGS[sys.argv[1]]
    profile = os.path.join(OUT, "profile")
    log = os.path.join(profile, "Logs", "cutkala.log")
    app = App(EXE, profile, env={**config["env"], "FILMCRAFT_FRAME_TIMING": "1"}, affinity=config["affinity"])
    try:
        app.call("ui.resize", {"width": 1700, "height": 1000})
        busy(app)
        time.sleep(4)
        marks = [os.path.getsize(log)]
        app.cmd("playhead.set", {"seconds": 0})
        time.sleep(1)
        app.call("ui.playback", {"action": "play"})
        print("pid", app.proc.pid, flush=True)
        time.sleep(float(os.environ.get("CUTKALA_HOLD", 9)))
        played = app.stats()["playback"]
        app.call("ui.playback", {"action": "stop"})
        marks.append(os.path.getsize(log))
        for i in range(120):
            app.cmd("playhead.set", {"frame": 10 + i * 7 % 300})
            time.sleep(1 / 60)
        time.sleep(0.5)
        marks.append(os.path.getsize(log))
    finally:
        app.close()
    data = open(log, "rb").read()
    for name, a, b in (("playing", marks[0], marks[1]), ("scrubbing", marks[1], marks[2])):
        text = data[a:b].decode("utf-8", "replace")
        kinds = "play" if name == "playing" else "scrub|settle"
        rows = [m for m in re.findall(rf"pass #\d+ (?:{kinds}).*? gap=([\d.]+) logic=([\d.]+).*? ui=([\d.]+)", text)]
        out = {"what": name, "passes": len(rows)}
        for i, key in enumerate(("gap", "logic", "ui")):
            v = sorted(float(r[i]) for r in rows) or [0]
            out[key + " ms"] = {"median": v[len(v) // 2], "95%": v[int(len(v) * 0.95)]}
        if name == "playing":
            out |= {"shown": played["shown"], "dropped": played["dropped"]}
        print(json.dumps(out), flush=True)


if __name__ == "__main__":
    main()
