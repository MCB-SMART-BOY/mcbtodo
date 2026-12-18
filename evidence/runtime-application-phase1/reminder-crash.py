"""Exercise the packaged daemon's interrupted reminder delivery in a temporary home."""

from contextlib import closing, contextmanager
from datetime import datetime, timedelta, timezone
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time


@contextmanager
def daemon(binaries, env):
    process = subprocess.Popen(
        [binaries / "mcbtodo-daemon"], env=env, start_new_session=True
    )
    try:
        yield process
    finally:
        if process.poll() is None:
            kill_daemon(process)


def kill_daemon(process):
    os.killpg(process.pid, signal.SIGKILL)
    assert process.wait(timeout=5) == -signal.SIGKILL


def observe(db_path):
    if not db_path.exists():
        return None
    with closing(sqlite3.connect(f"{db_path.as_uri()}?mode=ro", uri=True)) as db:
        try:
            return db.execute(
                """SELECT n.id, n.title, o.state, o.attempt_count, o.lease_until_ms
                   FROM reminder_notifications n
                   JOIN reminder_delivery_outbox o ON o.notification_id=n.id"""
            ).fetchall()
        except sqlite3.OperationalError as error:
            if "no such table" not in str(error):
                raise
            return None


def await_delivery(process, db_path, log, state, attempt):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        assert process.poll() is None, f"daemon exited with {process.returncode}"
        rows = observe(db_path)
        calls = log.read_text().splitlines() if log.exists() else []
        if rows:
            assert len(rows) == 1, rows
            if rows[0][2:4] == (state, attempt) and len(calls) == attempt:
                assert calls == ["Reminder|Interrupted reminder"] * attempt, calls
                print(f"{state}, attempt {attempt}, row={rows[0]!r}, calls={calls!r}", flush=True)
                return rows[0]
        time.sleep(0.02)
    raise AssertionError(f"timed out waiting for {state}, attempt {attempt}: {rows!r}")


def main(binaries):
    with tempfile.TemporaryDirectory(prefix="phase1-reminder-") as tmp:
        test_home = Path(tmp)
        helper = test_home / "notify-send"
        calls = test_home / "calls"
        helper.write_text(
            '#!/bin/sh\nprintf "%s|%s\\n" "$3" "$4" >> "$HOME/calls"\n'
            'if test -e "$HOME/hold"; then exec /usr/bin/sleep 30; fi\n'
        )
        helper.chmod(0o700)
        env = {
            "HOME": str(test_home),
            "PATH": f"{test_home}:/usr/bin:/bin",
            "DBUS_SESSION_BUS_ADDRESS": f"unix:path={test_home}/unused-bus",
        }
        subprocess.run([binaries / "mcbtodo", "init"], env=env, check=True)
        workspace = test_home / ".mcbtodo"
        reminder_dir = workspace / "vault" / "reminders"
        reminder_dir.mkdir(parents=True, exist_ok=True)
        at = (datetime.now(timezone.utc) - timedelta(minutes=1)).isoformat()
        (reminder_dir / "reminder.md").write_text(
            "---\nschema: mcbtodo.reminder/v1\nid: 00000000-0000-4000-8000-000000000007\n"
            f"schedule:\n  kind: once\n  at:\n    value: '{at}'\n    timezone: UTC\n"
            "---\n\n# Interrupted reminder\n"
        )
        db_path = workspace / "state" / "workflow.sqlite3"
        (test_home / "hold").touch()
        with daemon(binaries, env) as process:
            before = await_delivery(process, db_path, calls, "in_flight", 1)
            assert before[4] is not None
            kill_daemon(process)
            assert observe(db_path) == [before]
            print("SIGKILL left one durable in-flight occurrence", flush=True)
        (test_home / "hold").unlink()

        with daemon(binaries, env) as process:
            after = await_delivery(process, db_path, calls, "delivered", 2)
            assert after[:2] == before[:2] and after[4] is None

        with daemon(binaries, env) as process:
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                status = subprocess.run(
                    [binaries / "mcbtodo", "timer", "status"], env=env, timeout=5,
                    capture_output=True,
                )
                if status.returncode == 0:
                    break
                time.sleep(0.02)
            else:
                raise AssertionError("daemon failed to accept IPC after second restart")
            time.sleep(2)
            assert process.poll() is None
            subprocess.run(
                [binaries / "mcbtodo", "timer", "status"], env=env, check=True,
                timeout=5,
            )
            assert observe(db_path) == [after]
            assert len(calls.read_text().splitlines()) == 2
            print("Second restart preserved the same Inbox ID and did not retry delivered work")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
