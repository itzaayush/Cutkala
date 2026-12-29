"""Drives Cutkala through its local control channel, for repeatable measurements.

Standard library only, so it runs unchanged on Windows and macOS.
"""

import ctypes
import json
import os
import secrets
import socket
import subprocess
import sys
import time

M2_LIKE_AFFINITY = 0xF0055  # i7-13850HX: fast cores 0,2,4,6 (one thread each) + small cores 16-19


class App:
    def __init__(self, exe, data_dir, port=None, env=None, affinity=None):
        port = port or int(os.environ.get("CUTKALA_PORT", 9886))
        os.makedirs(data_dir, exist_ok=True)
        self.token = secrets.token_hex(32)
        full_env = {**os.environ, "FILMCRAFT_CONTROL_TOKEN": self.token, **(env or {})}
        args = [exe, "--control", str(port), "--control-input-only", "--empty", "--no-recover", "--data-dir", data_dir]
        self.proc = subprocess.Popen(args, env=full_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if affinity and sys.platform == "win32":
            k = ctypes.WinDLL("kernel32", use_last_error=True)
            k.SetProcessAffinityMask.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
            if not k.SetProcessAffinityMask(int(self.proc._handle), affinity):
                raise OSError("could not limit the process to the M2-like cores")
        self.port, self.n, self.sock = port, 0, None
        deadline = time.time() + 90
        while time.time() < deadline:
            try:
                self._connect()
                self.call("ui.inspect")
                return
            except (OSError, ValueError, RuntimeError):
                time.sleep(0.4)
        self.close()
        raise RuntimeError("Cutkala did not answer on its control port")

    def _connect(self):
        self.sock = socket.create_connection(("127.0.0.1", self.port), timeout=5)
        self.sock.settimeout(110)
        self.f = self.sock.makefile("rwb")
        self.call("auth", {"token": self.token})

    def call(self, method, params=None):
        self.n += 1
        req = {"id": self.n, "method": method, "params": params or {}}
        self.f.write((json.dumps(req) + "\n").encode())
        self.f.flush()
        line = self.f.readline()
        if not line:
            raise OSError("connection closed")
        r = json.loads(line)
        if not r.get("ok"):
            raise RuntimeError(f"{method} {params}: {r.get('error')}")
        return r.get("result")

    def cmd(self, command, params=None):
        return self.call("engine.execute", {"command": command, "params": params or {}})

    def stats(self):
        return self.call("perf.stats")

    def memory_mb(self):
        if sys.platform != "win32":
            out = subprocess.run(["ps", "-o", "rss=", "-p", str(self.proc.pid)], capture_output=True, text=True)
            return round(int(out.stdout.strip() or 0) / 1024)

        class Counters(ctypes.Structure):
            _fields_ = [("cb", ctypes.c_ulong), ("faults", ctypes.c_ulong)] + [
                (n, ctypes.c_size_t) for n in ("peak_ws", "ws", "a", "b", "c", "d", "pagefile", "peak_pagefile", "private")
            ]

        c = Counters()
        c.cb = ctypes.sizeof(c)
        k = ctypes.WinDLL("kernel32")
        k.K32GetProcessMemoryInfo.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_ulong]
        k.K32GetProcessMemoryInfo(int(self.proc._handle), ctypes.byref(c), c.cb)
        return round(c.private / 2**20)

    def close(self):
        try:
            self.call("app.quit")
            self.proc.wait(8)
        except Exception:
            pass
        if self.proc.poll() is None:
            self.proc.terminate()
            self.proc.wait(8)
