"""Start the emulator build, open the demo project through the control port and look at a picture.

Run by .github/workflows/android.yml inside the emulator action. Leaves screenshots and the log in out/.
"""
import json
import os
import re
import pathlib
import socket
import subprocess
import sys
import time
import xml.etree.ElementTree as ElementTree

APP = "io.github.itzaayush.cutkala.emulator"
OUT = pathlib.Path("out")
TOKEN = os.environ["CUTKALA_CONTROL_TOKEN"]


def fail(why):
    # an annotation, which can be read without signing in to GitHub
    print("::error::" + why[-3000:].replace("%", "%25").replace("\n", "%0A"), flush=True)
    (OUT / "failed.txt").write_text(why, encoding="utf-8")
    sys.exit(1)


def note(what):
    print("::notice::" + what)
    with (OUT / "notes.txt").open("a", encoding="utf-8") as f:
        f.write(what + "\n")


def adb(*args, check=True, binary=False):
    r = subprocess.run(["adb", *args], capture_output=True, timeout=180)
    if check and r.returncode:
        say = (r.stdout + r.stderr).decode(errors="replace").strip()
        fail(f"adb {' '.join(args)}: {say}")
    return r.stdout if binary else r.stdout.decode(errors="replace")


def clear_the_way():
    """Close the box of another app that froze. Ours must not."""
    for _ in range(5):
        focus = [l for l in adb("shell", "dumpsys", "window", check=False).splitlines() if "mCurrentFocus" in l and "Not Responding: " in l]
        if not focus:
            return
        app = focus[0].split("Not Responding: ")[1].rstrip("}").strip()
        if app == APP:
            finish("the app does not respond")
        print("closing", app)
        adb("shell", "am", "force-stop", app, check=False)
        time.sleep(3)


def screenshot(name):
    (OUT / name).write_bytes(adb("exec-out", "screencap", "-p", binary=True))


def finish(why):
    screenshot("last.png")
    log = adb("logcat", "-d", "-v", "time", check=False)
    (OUT / "logcat.txt").write_text(log, encoding="utf-8")
    keep = [l for l in log.splitlines() if any(w in l for w in ("cutkala", "RustStdoutStderr", "AndroidRuntime", "DEBUG   :", "libc    :"))]
    print("\n".join(keep[-90:]))
    if why:
        fail(why + "\n" + "\n".join(l[:220] for l in keep[-28:]))


class Control:
    def __init__(self):
        self.s = socket.create_connection(("127.0.0.1", 7878), timeout=60)
        self.f = self.s.makefile("rwb")
        self.id = 0
        self.call("auth", token=TOKEN)

    def call(self, method, **params):
        self.id += 1
        self.f.write((json.dumps({"id": self.id, "method": method, "params": params}) + "\n").encode())
        self.f.flush()
        line = self.f.readline()
        if not line:
            finish(f"{method}: the app closed the connection")
        r = json.loads(line)
        if r.get("error"):
            finish(f"{method}: {r['error']}")
        return r.get("result")


def nodes():
    """What another app shows (Cutkala draws itself, so it is not in here): text and place."""
    dump = adb("exec-out", "uiautomator", "dump", "/dev/tty", check=False)
    found = re.search(r"<hierarchy.*</hierarchy>", dump, re.S)
    out = []
    for n in ElementTree.fromstring(found[0]).iter("node") if found else []:
        a, b, c, d = map(int, re.findall(r"\d+", n.get("bounds")))
        for words in (n.get("text"), n.get("content-desc")):
            if words:
                out.append((words, (a + c) // 2, (b + d) // 2))
    return out


def press(words, hold=False, wait=90):
    """Press what says `words` in Android's own screens."""
    deadline = time.time() + wait
    while True:
        seen = nodes()
        for text, x, y in seen:
            if text.lower() == words.lower():
                adb("shell", "input", "swipe", *map(str, (x, y, x, y, 1200 if hold else 60)))
                time.sleep(2)
                return
        if time.time() > deadline:
            finish(f"no {words!r} to press, only {[s[0] for s in seen][:40]}")
        time.sleep(2)


def find(name):
    """Bring a clip into view: from Recent, or through Videos and its album as a person would."""
    for _ in range(6):
        if any(text == name for text, _, _ in nodes()):
            return
        time.sleep(2)
    screenshot("not in recent.png")
    note(f"{name} is not under Recent")
    press("Show roots")
    press("Videos")
    press("Camera")


def tap(x, y):
    adb("shell", "input", "swipe", *map(str, (x, y, x, y, 60)))


def in_app():
    return any("mCurrentFocus" in l and f"{APP}/" in l for l in adb("shell", "dumpsys", "window", check=False).splitlines())


def leave_picker():
    """Android's Back: up a folder at a time, then out."""
    for _ in range(8):
        adb("shell", "input", "keyevent", "KEYCODE_BACK")
        time.sleep(3)
        if in_app():
            return
    finish("Back does not leave the picker")


def back_in_app():
    deadline = time.time() + 90
    while not in_app():
        if time.time() > deadline:
            finish("the picker did not close")
        time.sleep(1)
    time.sleep(6)


def start():
    adb("shell", "am", "force-stop", APP)
    adb("logcat", "-c")
    adb("shell", "am", "start", "-W", "-n", f"{APP}/io.github.itzaayush.cutkala.MainActivity")
    adb("forward", "tcp:7878", "tcp:7878")
    deadline = time.time() + 180
    while "control server listening" not in adb("logcat", "-d", check=False):
        if time.time() > deadline or not adb("shell", "pidof", APP, check=False).strip():
            finish("the app did not start")
        time.sleep(3)
    time.sleep(8)


# at 1280x800 points, on the start page and in the header
CHOOSE_CLIPS = (456, 590)
IMPORT = (83, 22)
CAMERA = "/storage/emulated/0/DCIM/Camera"


def has(c, *paths):
    copy = "/storage/emulated/0/Documents/check.cutkala"
    c.call("engine.execute", command="file.saveCopy", params={"path": copy})
    project = adb("exec-out", "cat", copy)
    for path in paths:
        if path not in project:
            finish(f"{path} is not in the project: {project[:1500]}")
    return project


def pick_files():
    """Choose clips and save with Android's picker, with fingers only."""
    adb("shell", "mkdir", "-p", CAMERA)
    for clip in sorted(pathlib.Path("clips").glob("*.mp4")):
        adb("push", str(clip), f"{CAMERA}/{clip.name}")
    adb("shell", "content", "call", "--uri", "content://media", "--method", "scan_volume", "--arg", "external_primary", check=False)
    known = adb("shell", "content", "query", "--uri", "content://media/external/video/media", "--projection", "_display_name:date_modified:date_added:is_pending", check=False)
    # the picker as any app opens it, to compare with
    adb("shell", "am", "start", "-a", "android.intent.action.OPEN_DOCUMENT", "-c", "android.intent.category.OPENABLE", "-t", "'video/*'", check=False)
    time.sleep(8)
    note("Android knows: " + known.replace("\n", " / ") + " A plain picker shows: " + str([n[0] for n in nodes()]))
    screenshot("plain picker.png")
    leave_picker()
    back_in_app()

    tap(*CHOOSE_CLIPS)
    time.sleep(6)
    screenshot("picker.png")
    find("Beach walk.mp4")
    press("Beach walk.mp4")
    back_in_app()
    screenshot("picked.png")
    has(Control(), f"{CAMERA}/Beach walk.mp4")

    tap(*IMPORT)
    find("Night ride.mp4")
    press("Night ride.mp4", hold=True)
    press("City day.mp4")
    screenshot("picking several.png")
    press("Select")
    back_in_app()
    c = Control()
    has(c, f"{CAMERA}/Night ride.mp4", f"{CAMERA}/City day.mp4")

    c.call("ui.menu.invoke", id="file.save")
    time.sleep(6)
    screenshot("saving.png")
    press("Save")
    back_in_app()
    saved = adb("shell", "ls", "-l", "/storage/emulated/0/Documents/Cutkala", check=False)
    if not re.search(r" [1-9]\d{2,} .*\.cutkala", saved):
        finish(f"the project was not saved: {saved}")

    # leaving the picker without a choice must not leave the app waiting for one
    tap(*IMPORT)
    time.sleep(5)
    leave_picker()
    back_in_app()
    tap(*IMPORT)
    time.sleep(5)
    if in_app():
        finish("the app takes no press after a cancelled choice")
    leave_picker()
    back_in_app()

    # without access to all files a clip is still read: where it is if Android lets this app read what
    # was chosen, and from a copy if not
    adb("shell", "appops", "set", APP, "MANAGE_EXTERNAL_STORAGE", "deny")
    start()
    # the start page has the saved project now where its place for clips was
    Control().call("engine.execute", command="file.newProject", params={"force": True})
    time.sleep(4)
    tap(*IMPORT)
    press("Not now")
    find("City day.mp4")
    press("City day.mp4")
    back_in_app()
    project = has(Control(), "City day.mp4", '"codec":"H.264')
    copied = "Cutkala/Clips/City day.mp4" in project
    screenshot("copied.png")
    adb("shell", "appops", "set", APP, "MANAGE_EXTERNAL_STORAGE", "allow")
    note("clips were chosen and saved with Android's picker. Without access to all files the clip was " + ("copied" if copied else "read where it is"))
    start()


def main():
    OUT.mkdir(exist_ok=True)
    adb("install", "-r", "dist/Cutkala-emulator.apk")
    adb("shell", "appops", "set", APP, "MANAGE_EXTERNAL_STORAGE", "allow")
    # fewer pixels: without a graphics chip the tablet's own size takes a second for each frame, and
    # a finger then seems to press for longer than a tap
    adb("shell", "wm", "size", "1280x800")
    adb("shell", "wm", "density", "160")
    # the emulator's own boxes: a hint about full screen, and slow apps of Google's
    adb("shell", "settings", "put", "secure", "immersive_mode_confirmations", "confirmed")
    adb("shell", "settings", "put", "global", "hide_error_dialogs", "1")
    adb("shell", "pm", "grant", APP, "android.permission.POST_NOTIFICATIONS")
    start()
    screenshot("start.png")
    pick_files()
    c = Control()
    c.call("engine.execute", command="file.openDemoProject", params={})
    time.sleep(8)
    screenshot("project.png")
    if "Method not found" in adb("logcat", "-d", check=False):
        finish("Rust and MainActivity.kt do not agree")
    run = lambda command, **params: c.call("engine.execute", command=command, params=params)
    print("commands work:", str(run("jobs.list"))[:200])

    # a finger along the timeline
    clear_the_way()
    where = lambda: [run("state.inspect"), run("sequence.inspect")]
    before = json.dumps(where())
    width, height = (int(n) for n in adb("shell", "wm", "size").split()[-1].split("x"))
    width, height = max(width, height), min(width, height)
    # on the clips, which end at 0.62 of the width where the picture stands beside the timeline
    adb("shell", "input", "swipe", *(str(int(n)) for n in (width * 0.55, height * 0.8, width * 0.38, height * 0.8, 400)))
    time.sleep(12)
    screenshot("swiped.png")
    if json.dumps(where()) == before:
        finish("a finger on the timeline moved nothing")

    # one finger on a list moves the list, and presses nothing in it
    clear_the_way()
    screenshot("list.png")
    edits = json.dumps(where())
    adb("shell", "input", "swipe", *(str(int(n)) for n in (width * 0.47, height * 0.47, width * 0.47, height * 0.32, 400)))
    time.sleep(12)
    screenshot("list moved.png")
    if (OUT / "list moved.png").read_bytes() == (OUT / "list.png").read_bytes():
        finish("one finger does not move a list")
    if json.dumps(where()) != edits:
        finish("a finger that moved a list pressed something in it")

    # typing: a tap in the Project panel's search field, then letters
    clear_the_way()
    adb("shell", "input", "tap", str(int(width * 0.086)), str(int(height * 0.168)))
    time.sleep(6)
    before = json.dumps(where())
    adb("shell", "input", "text", "ocean")
    time.sleep(6)
    screenshot("typed.png")
    if json.dumps(where()) != before:
        finish("typing in the search field worked as shortcuts")
    adb("shell", "input", "keyevent", "KEYCODE_BACK")

    # a video through Android's encoder, and back through its decoder
    video = "/storage/emulated/0/Movies/Cutkala/emulator.mp4"
    run("file.exportMedia", path=video, preset="Instagram Reel", range="custom", startSeconds=0, endSeconds=3.1)
    deadline = time.time() + 1200
    while True:
        job = run("jobs.list")
        job = (job.get("jobs") if isinstance(job, dict) else job)[-1]
        if job["finished"]:
            break
        if time.time() > deadline:
            finish(f"the export did not end: {job}")
        time.sleep(3)
    print("export:", json.dumps(job)[:600])
    size = adb("shell", "stat", "-c", "%s", video, check=False).strip()
    if not size.isdigit() or int(size) < 20_000:
        finish(f"no exported video: {size}, {job}")
    time.sleep(2)
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    run("file.newProject", force=True)
    run("file.newSequence", name="Reel", width=1080, height=1920, fps=30, video=2, audio=1)
    item = run("file.import", paths=[video])["items"][0]
    run("timeline.place", item=item, track="V1", seconds=0)
    run("playhead.set", seconds=1)
    since = time.time()
    while (stats := c.call("perf.stats"))["monitor"]["frame"] != 30:
        if time.time() - since > 120:
            finish(f"the exported video does not show: {json.dumps(stats['monitor'])} {json.dumps(stats.get('decode'))}")
        time.sleep(1)
    note(f"the exported video showed after {time.time() - since:.0f} s, decoded by {json.dumps(stats['decode'].get('hardware'))}")
    # the export kept the emulated graphics busy: they have to catch up
    time.sleep(20)
    screenshot("exported.png")

    # opened while the screen is turned: a change of the screen before the window is there
    for turn in ("1", "0"):
        adb("shell", "am", "force-stop", APP)
        adb("shell", "settings", "put", "system", "accelerometer_rotation", "0")
        adb("shell", "am", "start", "-n", f"{APP}/io.github.itzaayush.cutkala.MainActivity")
        adb("shell", "settings", "put", "system", "user_rotation", turn)
        adb("shell", "wm", "density", "200" if turn == "1" else "160")
        time.sleep(15)
        if not adb("shell", "pidof", APP, check=False).strip():
            finish("the app closed when the screen turned while it opened")
    screenshot("turned.png")

    # a phone's size in points, with a quarter of its pixels: without a graphics chip a frame of all
    # of them takes eight seconds and is dropped, so that no picture shows what a finger did
    adb("shell", "am", "force-stop", APP)
    adb("shell", "wm", "size", "540x1170")
    adb("shell", "wm", "density", "210")
    # with a camera in the screen
    adb("shell", "cmd", "overlay", "enable", "com.android.internal.display.cutout.emulation.tall", check=False)
    adb("shell", "settings", "put", "system", "user_rotation", "0")
    time.sleep(10)
    adb("shell", "am", "start", "-W", "-n", f"{APP}/io.github.itzaayush.cutkala.MainActivity")
    time.sleep(25)
    screenshot("phone.png")
    if (OUT / "phone.png").stat().st_size < 20_000:
        finish("nothing is drawn at a phone's size")
    if not adb("shell", "pidof", APP, check=False).strip():
        finish("the app closed")
    # one finger moves the start page, which is taller than a phone
    adb("shell", "input", "swipe", "270", "850", "270", "350", "350")
    time.sleep(15)
    screenshot("phone scrolled.png")
    if (OUT / "phone scrolled.png").read_bytes() == (OUT / "phone.png").read_bytes():
        finish("one finger does not move the start page")
    finish(None)


main()