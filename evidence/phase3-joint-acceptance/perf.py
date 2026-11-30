# /// script
# requires-python = ">=3.11"
# dependencies = ["pyte==0.8.2"]
# ///
# SPDX-License-Identifier: Apache-2.0
"""Measure the real 110×52 PTY on a read-only copy of the §18 fixture."""
import argparse
import fcntl
import json
import math
import os
from pathlib import Path
import pty
import select
import shutil
import socket
import socketserver
import statistics
import struct
import subprocess
import termios
import threading
import time

import pyte


WIDTH, HEIGHT = 110, 52
DATE = "2027-01-31"
NEXT = "2027-02-01"
ITEM = "Fixture Focus Anchor 0006"


def receive(stream):
    header = stream.read(4)
    size, = struct.unpack(">I", header)
    assert 0 < size <= 65536, size
    payload = stream.read(size)
    assert len(payload) == size
    return header + payload, json.loads(payload)["body"]


def exchange(address, request, copy_to=None):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(8)
        sock.connect(str(address))
        sock.sendall(request)
        with sock.makefile("rb") as stream:
            count = frames = 0
            while True:
                raw, body = receive(stream)
                frames += 1
                count += len(body.get("items", []))
                if copy_to is not None:
                    copy_to.sendall(raw)
                if not body.get("more"):
                    return count, frames, body


def calendar(date, end=None, zone="Asia/Shanghai"):
    return {"command": "calendar_stream", "start": date, "through": end or date, "timezone": zone}


def wire(command):
    payload = json.dumps({"protocol_version": 1, "body": command}).encode()
    return struct.pack(">I", len(payload)) + payload


class Relay(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True

    def __init__(self, address, upstream, held_command):
        self.upstream = upstream
        self.held_command = held_command
        self.hold = threading.Event()
        self.received = threading.Event()
        self.release = threading.Event()
        super().__init__(str(address), Handler)


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        try:
            raw, request = receive(self.rfile)
            if (self.server.hold.is_set()
                    and request["command"] == self.server.held_command
                    and request.get("start", NEXT) == NEXT):
                self.server.received.set()
                if not self.server.release.wait(8):
                    return
            exchange(self.server.upstream, raw, self.request)
        except (BrokenPipeError, ConnectionResetError):
            pass


class Pty:
    def __init__(self, command, env, out):
        self.fd, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", HEIGHT, WIDTH, 0, 0))
        self.err = out.with_suffix(".stderr").open("wb")
        self.raw = out.with_suffix(".pty").open("wb")
        self.screen = pyte.Screen(WIDTH, HEIGHT)
        self.vt = pyte.ByteStream(self.screen)
        self.child = subprocess.Popen(["setsid", "--ctty", *command], env=env, stdin=slave, stdout=slave, stderr=self.err)
        os.close(slave)
        self.out = out

    def wait(self, predicate):
        until = time.monotonic() + 8
        while True:
            frame = "\n".join(self.screen.display)
            if predicate(frame):
                return time.perf_counter_ns()
            remaining = until - time.monotonic()
            if remaining <= 0 or not select.select([self.fd], [], [], remaining)[0]:
                raise AssertionError(f"Timed out\n{frame}")
            data = os.read(self.fd, 65536)
            self.raw.write(data)
            self.vt.feed(data)

    def key(self, key):
        start = time.perf_counter_ns()
        os.write(self.fd, key)
        return start

    def close(self, success):
        try:
            if success:
                self.key(b"q")
                assert self.child.wait(timeout=3) == 0
        finally:
            if self.child.poll() is None:
                self.child.kill()
                self.child.wait()
            self.out.with_suffix(".screen").write_text("\n".join(self.screen.display))
            os.close(self.fd)
            self.raw.close()
            self.err.close()


def month(date, data=False):
    return lambda frame: (
        f"Month  {date}" in frame
        and (not data or (f"▶{date[:7]}" in frame and ITEM in frame))
    )


def contains(marker):
    return lambda frame: marker in frame


def elapsed(start, end):
    return round((end - start) / 1_000_000, 4)


def measure_pty(command, env, out, add, relay=None):
    session = Pty(command, env, out)
    passed = False
    try:
        session.wait(month(DATE, True))
        if relay is not None and relay.held_command == "query_work_items":
            relay.hold.set()
            session.key(b" us")
            assert relay.received.wait(5), "WorkItem query never reached relay"
            session.wait(lambda f: "▶[1] List" in f and "Loading WorkItems" in f)
            for cycle in range(28):
                for label, key, marker in [
                    ("board", b"3", "▶[3] Board"),
                    ("list", b"1", "▶[1] List"),
                ]:
                    start = session.key(key)
                    ms = elapsed(start, session.wait(contains(marker)))
                    assert not relay.release.is_set()
                    if cycle >= 3:
                        add(f"held_tasks.{label}", ms)
            relay.release.set()
            session.wait(lambda f: "▶[1] List" in f and ITEM in f)
        elif relay is not None:
            relay.hold.set()
            session.key(b"l")
            assert relay.received.wait(5), "February request never reached relay"
            session.wait(lambda f: month(NEXT)(f) and "Loading Month" in f)
            for cycle in range(28):
                for label, key, predicate in [
                    ("open", b" ", contains("Actions")),
                    ("close", b"\x1b", lambda f: "Month  " + NEXT in f and "Space menu" in f),
                ]:
                    start = session.key(key)
                    ms = elapsed(start, session.wait(predicate))
                    assert not relay.release.is_set()
                    if cycle >= 3:
                        add(f"held_calendar.{label}", ms)
            relay.release.set()
            session.wait(month(NEXT, True))
        else:
            for cycle in range(28):
                for label, key, date in [
                    ("same_month", b"h", "2027-01-30"), ("same_month", b"l", DATE),
                    ("cross_month", b"l", NEXT), ("cross_month", b"h", DATE),
                ]:
                    start = session.key(key)
                    first = elapsed(start, session.wait(month(date)))
                    settled = elapsed(start, session.wait(month(date, label == "cross_month")))
                    if cycle >= 3:
                        add(f"{label}.feedback", first)
                        add(f"{label}.settled", settled)
            start = session.key(b" us")
            first = session.wait(contains("▶[1] List"))
            settled = session.wait(lambda f: "▶[1] List" in f and ITEM in f)
            add("tasks.first_entry.feedback", elapsed(start, first))
            add("tasks.first_entry.rows", elapsed(start, settled))
            for cycle in range(28):
                for label, key, marker in [("board", b"3", "▶[3] Board"), ("list", b"1", "▶[1] List")]:
                    start = session.key(key)
                    ms = elapsed(start, session.wait(contains(marker)))
                    if cycle >= 3:
                        add(f"tasks.{label}", ms)
        passed = True
    finally:
        session.close(passed)


def measure_task_entry(command, env, out, add):
    for cycle in range(28):
        session = Pty(command, env, out.with_name(f"{out.name}-{cycle}"))
        passed = False
        try:
            session.wait(month(DATE, True))
            start = session.key(b" us")
            first = session.wait(contains("▶[1] List"))
            settled = session.wait(lambda f: "▶[1] List" in f and ITEM in f)
            if cycle >= 3:
                add("tasks.entry.feedback", elapsed(start, first))
                add("tasks.entry.rows", elapsed(start, settled))
            passed = True
        finally:
            session.close(passed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bins", type=Path)
    parser.add_argument("vault", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--mode", choices=["all", "standalone"], default="all")
    parser.add_argument("--repeat-task-entry", action="store_true")
    args = parser.parse_args()
    args.out.mkdir(parents=True, mode=0o700, exist_ok=False)
    root = args.out.resolve()
    bins = args.bins.resolve()
    runtime = root / "runtime"
    runtime.mkdir(mode=0o700)
    cli, daemon = (bins / name for name in ("mcbtodo", "mcbtodo-daemon"))
    base = {k: v for k, v in os.environ.items() if not k.startswith("XDG_")}

    def env(home):
        return dict(base, HOME=str(home), XDG_RUNTIME_DIR=str(runtime), NO_COLOR="1",
                    TERM="xterm-256color", LC_ALL="C.UTF-8")

    samples = {}

    def add(label, ms):
        samples.setdefault(label, []).append(ms)

    real_home, front_home = root / "d", root / "t"
    for home in (real_home, front_home):
        cfg = home / ".config/mcbtodo"
        cfg.mkdir(parents=True, mode=0o700)
        home.chmod(0o700)
        (cfg / "config.toml").write_text('timezone = "Asia/Shanghai"\n')
        subprocess.run([cli, "init"], env=env(home), check=True, capture_output=True)
    vault = real_home / ".mcbtodo/vault"
    vault.rmdir()
    shutil.copytree(args.vault, vault)
    command = [cli, "tui", "--date", DATE]
    try:
        if args.mode == "all":
            with (root / "daemon.log").open("wb") as log:
                process = subprocess.Popen([daemon], env=env(real_home), stdout=log, stderr=log)
                address = real_home / ".mcbtodo/state/mcbtodo-daemon.sock"
                try:
                    for _ in range(300):
                        assert process.poll() is None
                        if address.is_socket():
                            break
                        time.sleep(.02)
                    for label, request, expected in (
                        ("jan", calendar("2027-01-01", DATE), 3),
                        ("feb", calendar(NEXT, "2027-02-28"), 738),
                        ("day", calendar(NEXT), 6),
                        ("outline", {"command": "outline", "timezone": "Asia/Shanghai"}, 10249),
                    ):
                        for cycle in range(28):
                            start = time.perf_counter_ns()
                            count, frames, body = exchange(address, wire(request))
                            assert count == expected and body["result"] != "error", (count, body)
                            if cycle >= 3:
                                add(f"ipc.{label}", elapsed(start, time.perf_counter_ns()))
                        print(label, count, frames, flush=True)
                    measure_pty(command, env(real_home), root / "connected", add)
                    if args.repeat_task_entry:
                        measure_task_entry(command, env(real_home), root / "connected-entry", add)
                    front = front_home / ".mcbtodo/state/mcbtodo-daemon.sock"
                    for held in ("calendar_stream", "query_work_items"):
                        with Relay(front, address, held) as relay:
                            thread = threading.Thread(target=relay.serve_forever)
                            thread.start()
                            try:
                                measure_pty(command, env(front_home), root / held, add, relay)
                            finally:
                                relay.release.set()
                                relay.shutdown()
                                thread.join()
                        front.unlink()
                finally:
                    process.terminate()
                    process.wait(timeout=5)
        local_command = [cli, "--vault", vault, *command[1:]]

        def add_local(label, ms):
            add(f"local.{label}", ms)

        measure_pty(local_command, env(front_home), root / "local", add_local)
        if args.repeat_task_entry:
            measure_task_entry(local_command, env(front_home), root / "local-entry", add_local)
    finally:
        (root / "samples.json").write_text(json.dumps(samples, indent=2) + "\n")
        for label, values in samples.items():
            values = sorted(values)
            p95 = values[math.ceil(.95 * len(values)) - 1]
            print(f"{label:33} n={len(values):2} min={values[0]:8.3f} "
                  f"p50={statistics.median(values):8.3f} p95={p95:8.3f} max={values[-1]:8.3f}")


if __name__ == "__main__":
    main()
