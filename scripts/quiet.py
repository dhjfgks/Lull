"""macOS release benchmark. Run from repo root; never quits a pre-existing app."""
import csv
import ctypes as c
import datetime
import hashlib
import os
from pathlib import Path
import subprocess as sp
import sys
import time

APP = Path("target/Lull.app/Contents/MacOS/Lull")
QUIT = "target/release/lull-ui"
lib = c.CDLL(None, use_errno=True)
lib.mach_absolute_time.restype = c.c_uint64
lib.mach_continuous_time.restype = c.c_uint64
base = (c.c_uint32 * 2)()
if lib.mach_timebase_info(c.byref(base)) or not base[1]:
    raise RuntimeError("Mach timebase unavailable")
NS = base[0] / base[1]


class Usage(c.Structure):
    # SDK sys/resource.h: rusage_info_v0.
    _fields_ = [("uuid", c.c_ubyte * 16)] + [(k, c.c_uint64) for k in
        "user system package interrupt pageins wired resident footprint start exit".split()]


def sample(pid):
    u = Usage()
    if lib.proc_pid_rusage(pid, 0, c.byref(u)):
        raise OSError(c.get_errno(), "proc_pid_rusage")
    return u, lib.mach_absolute_time(), lib.mach_continuous_time()


def measure(out, name, windows, hardware=True, env=None, app=APP):
    if sp.run(["pgrep", "-x", "Lull|lull-ui"], stdout=sp.DEVNULL).returncode != 1:
        raise RuntimeError("Exit Lull before measuring")
    with (out / (name + ".log")).open("x") as log, (out / (name + ".csv")).open("x") as stream:
        writer = csv.writer(stream)
        writer.writerow("end_local,pid,phase,seconds,wall_s,cpu_ms,cpu_pct,start_bytes,end_bytes,package_idle,interrupt,interrupt_per_s".split(","))
        print(datetime.datetime.now(), name, hashlib.sha256(app.read_bytes()).hexdigest(), flush=True)
        proc = sp.Popen([app] + (["--hardware"] if hardware else []), stdout=log, stderr=log, env=env)
        try:
            u, a, w = sample(proc.pid)
            start = u.start
            prev = Usage()
            before = start
            wall = w - (a - start)
            deadline = start
            for phase, seconds in windows:
                deadline += round(seconds * 1e9 / NS)
                time.sleep(max(0, (deadline - lib.mach_absolute_time()) * NS / 1e9))
                u, a, w = sample(proc.pid)
                if u.start != start or proc.poll() is not None:
                    raise RuntimeError("process changed")
                dt = (a - before) * NS / 1e9
                cpu = (u.user + u.system - prev.user - prev.system) * NS / 1e6
                irq = u.interrupt - prev.interrupt
                row = [datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
                       proc.pid, phase, round(dt, 5), round((w-wall)*NS/1e9, 5),
                       round(cpu, 4), round(cpu/dt/10, 6), prev.footprint or "",
                       u.footprint, u.package-prev.package, irq, round(irq/dt, 4)]
                writer.writerow(row)
                stream.flush()
                print(*row, flush=True)
                prev, before, wall = u, a, w
        finally:
            if proc.poll() is None:
                sp.run([QUIT, "--quit"], check=True, timeout=10)
            if proc.wait(timeout=15):
                raise RuntimeError("Lull did not exit normally")


if __name__ == "__main__":
    out = Path(sys.argv[1])
    stage = sys.argv[2] if len(sys.argv) > 2 else "all"
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 10
    if stage not in ("all", "cold", "long", "tray"):
        raise SystemExit("stage must be all, cold, long or tray")
    out.mkdir(parents=True, exist_ok=False)
    if stage in ("all", "cold"):
        for i in range(1, count + 1):
            measure(out, f"cold{i}", [("launch", 5), ("stable", 25)])
    if stage in ("all", "long"):
        for minutes in [30, 60]:
            measure(out, f"hardware{minutes}", [("launch", 5)] + [("hardware", 60)] * minutes)
    if stage in ("all", "tray"):
        measure(out, "tray", [("launch", 5)] + [("tray", 60)] * 3, hardware=False)
