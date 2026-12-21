"""Time a terminal app to its first loaded screen, as someone would see it.

    bench-app.py RUNS MARKER -- COMMAND...

Runs COMMAND in a 137x41 terminal (a pty, drawn with pyte), once to warm
the caches and then RUNS times, and prints one JSON line of medians:

- first_s:  seconds until the drawn screen matches MARKER, a regex only
            the loaded screen shows;
- held_mib: the memory the app holds once it has stopped working (no CPU
            for 1 s), as it would while someone uses it;
- peak_mib: the most the app and every process it started, plus any
            nix-daemon worker started meanwhile, held at once (sampled
            every 10 ms). Nix helpers run only while loading, so this
            peak lasts a moment.

Then it presses q, and kills what's left after 3 s. Linux only: it reads
/proc. scripts/bench.sh runs it.
"""

import fcntl
import json
import os
import pty
import re
import select
import signal
import statistics
import struct
import sys
import termios
import time

import pyte

W, H = 137, 41
HZ = os.sysconf("SC_CLK_TCK")


def procs():
    """pid -> (ppid, start time in ticks, name) for every process."""
    out = {}
    for d in os.listdir("/proc"):
        if not d.isdigit():
            continue
        try:
            s = open(f"/proc/{d}/stat").read()
        except OSError:
            continue
        name = s[s.index("(") + 1 : s.rindex(")")]
        f = s[s.rindex(")") + 2 :].split()
        out[int(d)] = (int(f[1]), int(f[19]), name)
    return out


def tree(root, ps, since):
    """The app and its descendants, and nix-daemon workers started since."""
    kids = {}
    for pid, (pp, _, _) in ps.items():
        kids.setdefault(pp, []).append(pid)

    def below(starts):
        seen, todo = set(), list(starts)
        while todo:
            p = todo.pop()
            if p not in seen:
                seen.add(p)
                todo += kids.get(p, [])
        return seen

    app = below([root])
    daemon = [
        p for p, (_, st, name) in ps.items()
        if name.startswith("nix-daemon") and st >= since and p not in app
    ]
    return app | below(daemon)


def status(pid, field):
    try:
        for line in open(f"/proc/{pid}/status"):
            if line.startswith(field):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


def cpu_ticks(pid):
    try:
        f = open(f"/proc/{pid}/stat").read()
        f = f[f.rindex(")") + 2 :].split()
        return int(f[11]) + int(f[12])
    except OSError:
        return 0


def once(marker, cmd):
    screen = pyte.Screen(W, H)
    stream = pyte.ByteStream(screen)
    since = int(float(open("/proc/uptime").read().split()[0]) * HZ) - 1
    t0 = time.monotonic()
    pid, fd = pty.fork()
    if pid == 0:
        # Sized before the app starts, so its first look finds 137x41.
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", H, W, 0, 0))
        os.environ["TERM"] = "xterm-256color"
        os.environ["COLUMNS"], os.environ["LINES"] = str(W), str(H)
        try:
            os.execvp(cmd[0], cmd)
        finally:
            os._exit(127)

    first, peak, cpu, total = None, 0, {}, 0
    last_change, next_sample = time.monotonic(), 0.0
    while True:
        r, _, _ = select.select([fd], [], [], 0.005)
        if r:
            try:
                data = os.read(fd, 65536)
            except OSError:
                data = b""
            if not data:
                if first is None:
                    sys.exit(f"{cmd[0]} exited before its screen matched {marker.pattern!r}")
                sys.exit(f"{cmd[0]} exited by itself after its screen matched")
            stream.feed(data)
            # Some apps ask where the cursor is when they start.
            if b"\x1b[6n" in data:
                os.write(fd, f"\x1b[{screen.cursor.y + 1};{screen.cursor.x + 1}R".encode())
        now = time.monotonic()
        if first is None and marker.search("\n".join(screen.display)):
            first = now - t0
        if now >= next_sample:
            next_sample = now + 0.01
            ps = tree(pid, procs(), since)
            peak = max(peak, sum(status(p, "VmRSS:") for p in ps))
            # A process that has exited keeps its last reading.
            for p in ps:
                cpu[p] = cpu_ticks(p) or cpu.get(p, 0)
            t = sum(cpu.values())
            if t != total:
                total, last_change = t, now
        if first is not None and now - last_change > 1.0:
            break
        if now - t0 > 900:
            sys.exit(f"{cmd[0]}: no screen matching {marker.pattern!r} in 15 minutes")
    held = status(pid, "VmRSS:")

    try:
        os.write(fd, b"q")
    except OSError:
        pass
    end = time.monotonic() + 3
    while time.monotonic() < end:
        if os.waitpid(pid, os.WNOHANG)[0]:
            break
        try:
            if select.select([fd], [], [], 0.05)[0]:
                os.read(fd, 65536)
        except OSError:
            pass
    else:
        for p in tree(pid, procs(), since):
            try:
                os.kill(p, signal.SIGKILL)
            except OSError:
                pass
        os.waitpid(pid, 0)
    os.close(fd)
    return first, held / 1024, peak / 1024


def main():
    runs, marker = int(sys.argv[1]), re.compile(sys.argv[2])
    cmd = sys.argv[sys.argv.index("--") + 1 :]
    once(marker, cmd)
    got = [once(marker, cmd) for _ in range(runs)]
    med = [statistics.median(x[i] for x in got) for i in range(3)]
    print(json.dumps({"first_s": round(med[0], 3), "held_mib": round(med[1]),
                      "peak_mib": round(med[2])}))


main()
