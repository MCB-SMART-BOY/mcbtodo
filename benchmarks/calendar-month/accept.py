"""Compare two release builds using the Item 15 Vault and a real Linux PTY."""

import argparse
from datetime import date, timedelta
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import tempfile
import time

ZONE = "Asia/Shanghai"
LIMIT = 64 * 1024
ERROR = "calendar result exceeds the IPC size limit; try a smaller date range"
MANIFEST_SHA = "7321577d687245ac2ad47c18eea26c09b4050a252964e4629f9ac56189a98687"
DAYS = [date(2022, 6, 15), date(2020, 1, 15)]


def encoded(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode()


def digest(value):
    return hashlib.sha256(value).hexdigest()


def windows(day):
    month = day.replace(day=1)
    next_month = (month + timedelta(days=32)).replace(day=1)
    week = day - timedelta(days=day.weekday())
    return {
        "day": (day, day),
        "week": (week, week + timedelta(days=6)),
        "month": (month, next_month - timedelta(days=1)),
    }


def query(path, command, start, through):
    body = dict(command=command, start=str(start), through=str(through), timezone=ZONE)
    request = encoded(dict(protocol_version=1, body=body))
    frames, sizes = [], []
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(3)
        sock.connect(str(path))
        sock.sendall(struct.pack(">I", len(request)) + request)
        with sock.makefile("rb") as response:
            while True:
                size, = struct.unpack(">I", response.read(4))
                assert 0 < size <= LIMIT, size
                data = response.read(size)
                assert len(data) == size
                frame = json.loads(data)
                assert frame["protocol_version"] == 1, frame
                sizes.append(size)
                frames.append(frame["body"])
                if not frames[-1].get("more", False):
                    assert response.read(1) == b"", "unexpected extra terminal frame data"
                    return frames, sizes


def record_query(path, command, label, start, through, expected, error=None):
    frames, sizes = query(path, command, start, through)
    if error is not None:
        assert len(frames) == 1, frames
        frame = frames[0]
        assert frame["result"] == "error" and frame["code"] == "invalid_request", frame
        assert frame["message"].startswith(error), frame
        print(f"{label} {start}..{through} sizes={sizes} {frame['message']}", flush=True)
        return
    result = "calendar_chunk" if command == "calendar_stream" else "calendar"
    assert all(frame["result"] == result for frame in frames), frames
    if result == "calendar_chunk":
        assert [frame["more"] for frame in frames] == [True] * (len(frames) - 1) + [False]
    else:
        assert len(frames) == 1
    rows = [item for frame in frames for item in frame["items"]]
    assert rows == expected, f"{label} {start}..{through} differs from application projection"
    counts = [len(frame["items"]) for frame in frames]
    print(f"{label} {start}..{through} sizes={sizes} counts={counts} "
          f"rows={len(rows)} ordered_sha256={digest(encoded(rows))}", flush=True)
    return sizes


def capture(tmx, env, root, cli, day, label, out, month_error):
    def tmux(*args, check=True):
        return subprocess.run(tmx + list(args), env=env, cwd=root, check=check,
                              capture_output=True, text=True).stdout

    def screen(view, markers, error=None):
        deadline = time.monotonic() + 15
        while True:
            text = tmux("capture-pane", "-p", "-t", "accept", check=False)
            if all(marker in text for marker in markers) and (error or "Calendar error" not in text):
                break
            if time.monotonic() >= deadline:
                (out / f"{label}-{day}-{view}.screen").write_text(text)
                pane = tmux("display-message", "-p", "-t", "accept",
                            "#{pane_dead} #{pane_dead_status}", check=False).strip()
                raise AssertionError(f"{label} {day} {view} missing {markers!r}, "
                                     f"pane dead/status={pane!r}\n{text}")
            time.sleep(0.05)
        (out / f"{label}-{day}-{view}.screen").write_text(text)
        print(f"{label} {day} PTY {view}: {', '.join(markers)}", flush=True)

    month = ("Month", "Calendar error", "calendar result exceeds") if month_error else (
        "Month", day.strftime("%Y-%m"), "busy")
    try:
        tmux("new-session", "-d", "-s", "accept", "-x", "100", "-y", "30", str(cli), "tui",
             "--date", str(day))
        screen("startup-month", month, month_error)
        for view, markers in [("day", ("Day", str(day), "Phase 0", "busy")), ("week", ("Week", "Local")),
                              ("month", month)]:
            tmux("send-keys", "-t", "accept", "-l", f":view {view}")
            tmux("send-keys", "-t", "accept", "Enter")
            screen(view, markers, month_error and view == "month")
    finally:
        tmux("kill-server", check=False)


def try_daemon(label, daemon_bin, baseline, candidate, vault, projections, out, check_manifest):
    with tempfile.TemporaryDirectory(prefix="mcbtodo-item25-") as tmp:
        root = Path(tmp)
        env = {"HOME": str(root), "LANG": "C.UTF-8", "TZ": ZONE, "TERM": "xterm-256color",
               "PATH": os.defpath}
        subprocess.run([daemon_bin / "mcbtodo", "init"], env=env, cwd=root, check=True)
        (root / ".config/mcbtodo/config.toml").write_text(f'timezone = "{ZONE}"\n')
        local_vault = root / ".mcbtodo/vault"
        shutil.copytree(vault, local_vault, dirs_exist_ok=True)
        # The generated root inherits the caller's umask. The default Vault
        # checked by the TUI must stay private after copying it into this home.
        local_vault.chmod(0o700)
        path = root / ".mcbtodo/state/mcbtodo-daemon.sock"
        tmux_config = root / "accept.tmux.conf"
        tmux_config.write_text("set -g remain-on-exit on\n")
        tmux = [shutil.which("tmux"), "-f", str(tmux_config), "-S", str(root / "tmux.sock")]
        with (out / f"{label}-daemon.log").open("w") as log:
            process = subprocess.Popen([daemon_bin / "mcbtodo-daemon"], env=env, cwd=root,
                                       stdout=log, stderr=subprocess.STDOUT)
            try:
                deadline = time.monotonic() + 15
                while not path.exists():
                    assert process.poll() is None, f"{label} daemon exited"
                    assert time.monotonic() < deadline, f"{label} daemon socket not ready"
                    time.sleep(0.05)
                print(f"{label} daemon PID {process.pid}", flush=True)
                for day in DAYS:
                    for view, (start, through) in windows(day).items():
                        expected = projections[start, through]
                        record_query(path, "calendar", f"{label} legacy {view}", start, through,
                                     expected, ERROR if view == "month" else None)
                        if label == "candidate":
                            sizes = record_query(path, "calendar_stream", f"{label} stream {view}",
                                                 start, through, expected)
                            assert view == "month" or len(sizes) == 1
                            assert view != "month" or len(sizes) > 1
                    capture(tmux, env, root, daemon_bin / "mcbtodo", day, label, out,
                            label == "baseline")
                day = DAYS[0]
                if label == "baseline":
                    record_query(path, "calendar_stream", "baseline stream", day, day,
                                 projections[day, day],
                                 "IPC JSON error: unknown variant `calendar_stream`,")
                for client in (baseline, candidate):
                    cmd = [client / "mcbtodo", "calendar", "--daemon", "--date", str(day), "--json"]
                    actual = subprocess.check_output(cmd, cwd=root, env=env)
                    assert json.loads(actual) == projections[day, day]
                    print(f"{label} daemon + {'baseline' if client == baseline else 'candidate'} "
                          f"CLI: complete Day projection after decoding", flush=True)
                mixed_cli = candidate if label == "baseline" else baseline
                capture(tmux, env, root, mixed_cli / "mcbtodo", day, f"{label}-mixed", out, True)
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()
                print(f"{label} daemon exit={process.returncode}", flush=True)
        subprocess.run(check_manifest, cwd=local_vault, check=True)
        print(f"{label} Daemon Vault file digests verified", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("fixture", "baseline", "candidate", "projection", "out"):
        parser.add_argument(name, type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    args.out.mkdir(exist_ok=False, parents=True)
    vault = args.fixture / "vault"
    manifest = args.fixture / "expected/vault.sha256"
    assert digest(manifest.read_bytes()) == MANIFEST_SHA
    check_manifest = ["sha256sum", "--check", "--quiet", str(manifest)]
    subprocess.run(check_manifest, cwd=vault, check=True)
    counts = json.loads((args.fixture / "expected/fixture.json").read_text())["counts"]["documents"]
    assert counts == {"calendar-event": 840, "project": 125, "task": 10000, "work-unit": 22500}
    print(f"Item 15 fixture manifest {MANIFEST_SHA} verified, {counts}", flush=True)
    for name in ("baseline", "candidate"):
        for bin_name in ("mcbtodo", "mcbtodo-daemon"):
            binary = getattr(args, name) / bin_name
            print(f"{name} {bin_name} SHA-256 {digest(binary.read_bytes())}", flush=True)
    projections = {}
    for day in DAYS:
        for view, (start, through) in windows(day).items():
            rows = subprocess.check_output([args.projection, vault, str(start), str(through), ZONE])
            projections[start, through] = json.loads(rows)
            if view == "month":
                legacy_size = len(rows) + len(b'{"protocol_version":1,"body":{"result":"calendar","items":}}')
                assert legacy_size > LIMIT
                print(f"{start}..{through} projected legacy JSON payload: {legacy_size} bytes",
                      flush=True)
    for name in ("baseline", "candidate"):
        try_daemon(name, getattr(args, name), args.baseline, args.candidate, vault, projections,
                   args.out, check_manifest)
    subprocess.run(check_manifest, cwd=vault, check=True)
    print("All fixture file digests verified again after both Daemons stopped.")


if __name__ == "__main__":
    main()
