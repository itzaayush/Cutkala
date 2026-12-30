"""Start the emulator build, open the demo project through the control port and look at a picture.

Run by .github/workflows/android.yml inside the emulator action. Leaves screenshots and the log in out/.
"""
import json
import os
import pathlib
import socket
import subprocess
import sys
import time

APP = "io.github.itzaayush.cutkala.emulator"
OUT = pathlib.Path("out")
TOKEN = os.environ["CUTKALA_CONTROL_TOKEN"]


def adb(*args, check=True, binary=False):
    r = subprocess.run(["adb", *args], capture_output=True, timeout=180)
    if check and r.returncode:
        sys.exit(f"adb {' '.join(args)}: {r.stderr.decode(errors='replace')}")
    return r.stdout if binary else r.stdout.decode(errors="replace")


def screenshot(name):
    (OUT / name).write_bytes(adb("exec-out", "screencap", "-p", binary=True))


def finish(why):
    screenshot("last.png")
    log = adb("logcat", "-d", "-v", "time", check=False)
    (OUT / "logcat.txt").write_text(log, encoding="utf-8")
    keep = [l for l in log.splitlines() if any(w in l for w in ("cutkala", "RustStdoutStderr", "AndroidRuntime", "DEBUG   :", "libc    :"))]
    print("\n".join(keep[-90:]))
    if why:
        print(f"::error::{why}")
        sys.exit(1)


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


def main():
    OUT.mkdir(exist_ok=True)
    adb("install", "-r", "dist/Cutkala-emulator.apk")
    adb("shell", "appops", "set", APP, "MANAGE_EXTERNAL_STORAGE", "allow")
    adb("logcat", "-c")
    adb("shell", "am", "start", "-W", "-n", f"{APP}/io.github.itzaayush.cutkala.MainActivity")
    adb("forward", "tcp:7878", "tcp:7878")
    deadline = time.time() + 180
    while "control server listening" not in adb("logcat", "-d", check=False):
        if time.time() > deadline or not adb("shell", "pidof", APP, check=False).strip():
            finish("the app did not start")
        time.sleep(3)
    time.sleep(8)
    screenshot("start.png")
    c = Control()
    c.call("engine.execute", command="file.openDemoProject", params={})
    time.sleep(8)
    screenshot("project.png")
    print("commands work:", str(c.call("engine.execute", command="jobs.list", params={}))[:200])
    if not adb("shell", "pidof", APP, check=False).strip():
        finish("the app closed after opening a project")
    finish(None)


main()