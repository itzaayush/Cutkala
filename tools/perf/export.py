"""How long does a Reel export take, and does the file meet Instagram's rules?

Usage: python export.py <laptop|m2nv|m2intel> [test ...]
"""

import json
import os
import shutil
import struct
import subprocess
import sys
import time

from driver import App
from playback import CONFIGS, EXE, H60, HLG, LUT, OUT, REPO, SAMPLES

FFPROBE = os.environ.get("FFPROBE") or shutil.which("ffprobe") or os.path.join(os.path.dirname(REPO), "tools", "ffmpeg", "bin", "ffprobe.exe")
SOUND = os.path.join(SAMPLES, "sound.wav")
FILES = os.path.join(OUT, "exports")
SECONDS = int(os.environ.get("EXPORT_SECONDS", 20))

TESTS = {
    # name: (layers, hardware encoder and GPU rendering)
    "LUT, software": ([(H60, True)], "off"),
    "LUT, hardware on": ([(H60, True)], "auto"),
    "no LUT, hardware on": ([(H60, False)], "auto"),
    "HDR phone + LUT, hardware on": ([(HLG, True)], "auto"),
    "3 layers + LUT, hardware on": ([(H60, True), (HLG, True), (H60, True)], "auto"),
}


def boxes(data, start=0, end=None):
    end = len(data) if end is None else end
    while start + 8 <= end:
        size, kind = struct.unpack(">I4s", data[start:start + 8])
        head = 8
        if size == 1:
            size, head = struct.unpack(">Q", data[start + 8:start + 16])[0], 16
        size = size or end - start
        yield kind.decode("latin1"), start + head, start + size
        start += size


def mp4_layout(path):
    with open(path, "rb") as f:
        data = f.read()
    top = [(k, a, b) for k, a, b in boxes(data)]
    order = [k for k, _, _ in top]
    edits = {}
    for k, a, b in top:
        if k != "moov":
            continue
        for tk, ta, tb in boxes(data, a, b):
            if tk != "trak":
                continue
            handler, elst = "?", None
            for k2, a2, b2 in boxes(data, ta, tb):
                if k2 == "mdia":
                    for k3, a3, _ in boxes(data, a2, b2):
                        if k3 == "hdlr":
                            handler = data[a3 + 8:a3 + 12].decode("latin1")
                if k2 == "edts":
                    for k3, a3, b3 in boxes(data, a2, b2):
                        if k3 == "elst":
                            n = struct.unpack(">I", data[a3 + 4:a3 + 8])[0]
                            v1 = data[a3] == 1
                            step, fmt = (20, ">Qq") if v1 else (12, ">Ii")
                            elst = [struct.unpack(fmt, data[a3 + 8 + i * step:a3 + 8 + i * step + step - 4]) for i in range(n)]
            edits[handler] = elst
    return order, edits


def check(path):
    q = lambda *a: json.loads(subprocess.run([FFPROBE, "-v", "error", "-of", "json", *a, path], capture_output=True, text=True).stdout)
    info = q("-show_format", "-show_streams")
    v = next(s for s in info["streams"] if s["codec_type"] == "video")
    a = next((s for s in info["streams"] if s["codec_type"] == "audio"), {})
    pk = q("-select_streams", "v:0", "-show_entries", "packet=flags,size")["packets"]
    keys = [i for i, p in enumerate(pk) if "K" in p["flags"]]
    order, edits = mp4_layout(path)
    fps = eval(v["avg_frame_rate"])
    size = [int(p["size"]) for p in pk]
    second = [sum(size[i:i + round(fps)]) * 8 / 1e6 for i in range(0, len(size) - round(fps) + 1, round(fps))]
    return {
        "size": f'{v["width"]}x{v["height"]}',
        "codec": f'{v["codec_name"]} {v.get("profile")} L{v.get("level")}',
        "pixels": v["pix_fmt"],
        "fps": round(fps, 3),
        "frames": len(pk),
        "video Mbps": round(sum(size) * 8 / (len(pk) / fps) / 1e6, 2),
        "busiest second Mbps": round(max(second), 2),
        "largest gap between keyframes": max(b - a for a, b in zip(keys, keys[1:] + [len(pk)])),
        "B-frames": v.get("has_b_frames"),
        "colour tags": [v.get("color_range"), v.get("color_space"), v.get("color_transfer"), v.get("color_primaries")],
        "audio": [a.get("codec_name"), a.get("sample_rate"), a.get("channels"), a.get("bit_rate")],
        "index at the start": "moov" in order and "mdat" in order and order.index("moov") < order.index("mdat"),
        "edit lists": edits,
        "file MB": round(os.path.getsize(path) / 1e6, 1),
    }


def export(app, config, name):
    layers, hw = TESTS[name]
    app.cmd("file.newProject", {"name": "export"})
    app.cmd("file.newSequence", {"name": "Reel", "width": 1080, "height": 1920, "fps": 30, "video": 4, "audio": 2})
    for i, (path, lut) in enumerate(layers):
        item = app.cmd("file.import", {"paths": [path]})["items"][0]
        clip = app.cmd("timeline.place", {"item": item, "track": f"V{i + 1}", "seconds": 0, "audio": False})["clips"][0]
        app.cmd("clip.fillFrame", {"clips": [clip]})
        if i:
            app.cmd("effects.setParam", {"clip": clip, "effect": "motion", "param": "scale", "value": 30.0})
        if lut:
            app.cmd("lumetri.setInputLut", {"clip": clip, "path": LUT})
    sound = app.cmd("file.import", {"paths": [SOUND]})["items"][0]
    app.cmd("timeline.place", {"item": sound, "track": "A1", "seconds": 0})
    time.sleep(2)
    path = os.path.join(FILES, f"{config} - {name}.mp4".replace("+", "and"))
    if os.path.exists(path):
        os.remove(path)
    a, t0 = app.stats(), time.time()
    job = app.cmd("file.exportMedia", {
        "path": path, "format": "h264", "bitrateKbps": 20000, "maxBitrateKbps": 25000, "width": 1080, "height": 1920, "fps": 30,
        "range": "custom", "startSeconds": 0, "endSeconds": SECONDS, "hardwareEncoding": hw, "gpuRendering": hw, "wait": False,
    })["job"]
    peak, last = 0, {}
    while time.time() - t0 < 900:
        last = next((j for j in app.cmd("jobs.list") if j["id"] == job), {})
        peak = max(peak, app.memory_mb())
        if last.get("result") is not None:
            break
        time.sleep(0.2)
    wall = time.time() - t0
    b = app.stats()
    stages = {k: round((b["export"]["stages"][k] - a["export"]["stages"].get(k, 0)) / 1000, 1) for k in b["export"]["stages"]}
    hwf = b["export"]["hardware"]["frames"] - a["export"]["hardware"]["frames"]
    return {
        "test": name,
        "seconds of video": SECONDS,
        "export seconds": round(wall, 1),
        "times real time": round(SECONDS / wall, 2),
        "cores busy": round((b["process"]["cpuS"] - a["process"]["cpuS"]) / wall, 1),
        "peak memory MB": peak,
        "frames from hardware encoder": hwf,
        "frames decoded": sum(b["decode"]["hardware"][k] - a["decode"]["hardware"][k] for k in ("frames", "softwareFrames")),
        "stage seconds": stages,
        "result": last.get("result"),
        "file": check(path) if os.path.exists(path) else None,
    }


def main():
    config, wanted = sys.argv[1], sys.argv[2:] or list(TESTS)
    os.makedirs(FILES, exist_ok=True)
    out = []
    app = App(EXE, os.path.join(OUT, "profile"), **CONFIGS[config])
    try:
        for name in wanted:
            try:
                r = export(app, config, name)
            except (RuntimeError, OSError) as e:
                r = {"test": name, "error": str(e)[:500]}
            out.append(r)
            print(json.dumps(r), flush=True)
    finally:
        app.close()
    with open(os.path.join(OUT, f"export-{config}.json"), "w") as f:
        json.dump(out, f, indent=1)


if __name__ == "__main__":
    main()
