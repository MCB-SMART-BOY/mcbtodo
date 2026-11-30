# SPDX-License-Identifier: Apache-2.0
# /// script
# requires-python = ">=3.11"
# dependencies = ["pyte==0.8.2"]
# ///
"""Keep a real month response pending while the new agenda response is delivered."""

import json
import os
from pathlib import Path
import pty
import socket
import socketserver
import struct
import subprocess
import sys
import threading
import time

import pyte
from driver import read_until, set_winsize, snapshot


root, cli_arg, scenario = sys.argv[1:]
assert scenario in ("agenda", "quit")
root = Path(root)
socket_name = ".mcbtodo/state/mcbtodo-daemon.sock"
upstream_socket = root / "daemon" / socket_name
relay_socket = root / "tui" / socket_name
trace = []
month_received = threading.Event()
release_month = threading.Event()
month_settled = threading.Event()
agenda_delivered = threading.Event()
frames = {}
timing = {}


def receive(reader):
    header = reader.read(4)
    size, = struct.unpack(">I", header)
    assert 0 < size <= 65536, size
    payload = reader.read(size)
    assert len(payload) == size
    message = json.loads(payload)
    assert message["protocol_version"] == 1, message
    return header + payload, message["body"]


def trace_event(name, command, **details):
    trace.append(dict(event=name, command=command, monotonic=time.monotonic(), **details))


class Relay(socketserver.BaseRequestHandler):
    def handle(self):
        with self.request.makefile("rb") as reader:
            request, command = receive(reader)
        trace_event("requested", command)
        replies = []
        with socket.socket(socket.AF_UNIX) as upstream:
            upstream.settimeout(5)
            upstream.connect(str(upstream_socket))
            upstream.sendall(request)
            with upstream.makefile("rb") as reader:
                while True:
                    reply, response = receive(reader)
                    replies.append(reply)
                    if not response.get("more"):
                        break
        trace_event("upstream_completed", command, frames=len(replies), result=response["result"])
        window = (command.get("start"), command.get("through"))
        is_calendar = command["command"] == "calendar_stream"
        hold_month = is_calendar and window == ("2027-02-01", "2027-02-28") and not month_received.is_set()
        if hold_month:
            assert response["result"] != "error" and len(replies) > 1, response["result"]
            month_received.set()
            assert release_month.wait(8), "driver did not release the February month response"
        try:
            for reply in replies:
                self.request.sendall(reply)
        except (BrokenPipeError, ConnectionResetError):
            trace_event("client_cancelled", command)
        else:
            trace_event("delivered", command)
            if is_calendar and window == ("2027-02-01", "2027-02-01") and response["result"] != "error":
                agenda_delivered.set()
        if hold_month:
            month_settled.set()


def measure():
    env = dict(os.environ, HOME=str(root / "tui"), XDG_RUNTIME_DIR=str(root / "runtime"),
               TERM="xterm-256color", NO_COLOR="1", LANG="C.UTF-8")
    cols, rows = 110, 52
    master, slave = pty.openpty()
    set_winsize(slave, rows, cols)
    child = subprocess.Popen(["setsid", "--ctty", cli_arg, "tui", "--date", "2027-01-31"],
                             stdin=slave, stdout=slave, stderr=slave, env=env)
    os.close(slave)
    screen = pyte.Screen(cols, rows)
    stream = pyte.ByteStream(screen)
    raw = bytearray()

    def capture(label, markers, seconds):
        read_until(master, stream, raw, screen, markers, seconds)
        frames[label] = snapshot(screen)
        return all(marker in frames[label] for marker in markers)

    month = ["Month  2027-01-31", "▶2027-01", "Enter agenda"]
    agenda = ["Agenda  2027-02-01", "Fixture Focus Anchor 0006", "08:00–08:30  Fixture Focus Anchor 0006"]
    try:
        assert capture("startup", month, 8), "initial Month frame missing"
        os.write(master, b"l")
        assert month_received.wait(5), "did not capture a multi-frame February response"
        if scenario == "quit":
            assert capture("loading", ["Month  2027-02-01", "Loading Month"], 1), "Month was not loading"
            entered_at = time.monotonic()
            os.write(master, b"q")
            assert child.wait(timeout=0.25) == 0
            assert not release_month.is_set()
            timing["keypress_to_exit_ms"] = round((time.monotonic() - entered_at) * 1000, 3)
            return
        entered_at = time.monotonic()
        os.write(master, b"\r")
        shown_while_held = capture("agenda_before_release", agenda, 1.2)
        timing["agenda_before_release"] = shown_while_held
        if shown_while_held:
            timing["keypress_to_correct_agenda_ms"] = round((time.monotonic() - entered_at) * 1000, 3)
        agenda_was_delivered_while_held = agenda_delivered.wait(0.25)
        trace_event("release_old_month", {})
        release_month.set()
        assert month_settled.wait(5), "old February reply did not settle"
        if not shown_while_held:
            assert capture("agenda_after_release", agenda, 5), "expected Agenda was never reached"
        capture("final_after_old_reply", [], 0.35)
        os.write(master, b"q")
        assert child.wait(timeout=4) == 0
        assert all(marker in frames["final_after_old_reply"] for marker in agenda), "late month reply changed the visible agenda"
        assert shown_while_held and agenda_was_delivered_while_held, "agenda could not load while old month reply was held"
    finally:
        release_month.set()
        if child.poll() is None:
            child.kill()
            child.wait(timeout=4)
        os.close(master)
        (root / "order.pty.raw").write_bytes(raw)
        (root / "order.frames.json").write_text(json.dumps(frames, indent=2, ensure_ascii=False))
        (root / "order.timing.json").write_text(json.dumps(timing, indent=2))


with socketserver.ThreadingUnixStreamServer(str(relay_socket), Relay) as server:
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        measure()
    finally:
        server.shutdown()
        server.server_close()
        relay_socket.unlink()
        (root / "order.trace.json").write_text(json.dumps(trace, indent=2, ensure_ascii=False))
