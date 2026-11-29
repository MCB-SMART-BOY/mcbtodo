#!/usr/bin/env -S uv run --no-project
"""Real-PTY verification for Phase 3 calendar panes (standalone Vault + isolated Daemon)."""

from __future__ import annotations

import codecs
import contextlib
import fcntl
import gzip
import hashlib
import json
import os
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
import unicodedata
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

ANSI_CSI_RE = re.compile(r"\x1b\[([0-9;?]*?)([@-~])")
ANSI_OSC_RE = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
ANSI_CHARSET_RE = re.compile(r"\x1b[()][A-Za-z0-9]")

COLOR_SGR_CODES = {*range(30, 38), *range(40, 48), *range(90, 98), *range(100, 108), 38, 48}
TODAY = datetime.now(ZoneInfo("Asia/Shanghai")).date()
FIXTURE_TODAY = "2026-11-29"


def char_width(ch: str) -> int:
    if not ch or ord(ch) < 32 or ord(ch) == 127:
        return 0
    if unicodedata.combining(ch):
        return 0
    if unicodedata.east_asian_width(ch) in ("W", "F"):
        return 2
    return 1


class VtScreen:
    """Minimal VT100/CSI screen buffer sufficient for Ratatui alternate-screen frames."""

    def __init__(self, cols: int, rows: int) -> None:
        self.cols = cols
        self.rows = rows
        self.cx = 0
        self.cy = 0
        self.grid = [[" " for _ in range(cols)] for _ in range(rows)]
        self.pending = ""
        self.decoder = codecs.getincrementaldecoder("utf-8")()
        self.saw_color_sgr = False
        self.saw_sgr_bold_or_rev = False

    def resize(self, cols: int, rows: int) -> None:
        self.cols = cols
        self.rows = rows
        self.cx = min(self.cx, cols - 1)
        self.cy = min(self.cy, rows - 1)
        self.grid = [[" " for _ in range(cols)] for _ in range(rows)]

    def clear_all(self) -> None:
        self.grid = [[" " for _ in range(self.cols)] for _ in range(self.rows)]

    def feed(self, data: bytes) -> None:
        text = self.pending + self.decoder.decode(data)
        self.pending = ""
        i = 0
        n = len(text)
        while i < n:
            ch = text[i]
            if ch == "\x1b":
                if i + 1 >= n:
                    self.pending = text[i:]
                    return
                nxt = text[i + 1]
                if nxt == "[":
                    m = ANSI_CSI_RE.match(text, i)
                    if not m:
                        if n - i < 32:
                            self.pending = text[i:]
                            return
                        i += 2
                        continue
                    self._handle_csi(m.group(1), m.group(2))
                    i = m.end()
                    continue
                if nxt == "]":
                    m = ANSI_OSC_RE.match(text, i)
                    if not m:
                        if n - i < 256:
                            self.pending = text[i:]
                            return
                        i += 2
                        continue
                    i = m.end()
                    continue
                if nxt in ("(", ")"):
                    m = ANSI_CHARSET_RE.match(text, i)
                    if not m:
                        self.pending = text[i:]
                        return
                    i = m.end()
                    continue
                # Two-byte ESC sequence (e.g., ESC =, ESC >, ESC 7, ESC 8)
                i += 2
                continue
            if ch == "\r":
                self.cx = 0
                i += 1
                continue
            if ch == "\n":
                self.cy = min(self.rows - 1, self.cy + 1)
                i += 1
                continue
            if ch == "\b":
                self.cx = max(0, self.cx - 1)
                i += 1
                continue
            if ch == "\t":
                self.cx = min(self.cols - 1, ((self.cx // 8) + 1) * 8)
                i += 1
                continue
            w = char_width(ch)
            if w > 0 and 0 <= self.cy < self.rows and 0 <= self.cx < self.cols:
                self.grid[self.cy][self.cx] = ch
                if w == 2 and self.cx + 1 < self.cols:
                    self.grid[self.cy][self.cx + 1] = ""
                self.cx = min(self.cols, self.cx + w)
            i += 1

    def _handle_csi(self, params: str, final: str) -> None:
        if final == "m":
            nums = [int(p) for p in params.split(";") if p.isdigit()]
            if COLOR_SGR_CODES.intersection(nums):
                self.saw_color_sgr = True
            if any(code in (1, 4, 7) for code in nums):
                self.saw_sgr_bold_or_rev = True
            return
        if params.startswith("?"):
            # Private mode set/reset (alternate screen 1049, cursor 25, bracketed paste 2004)
            if "1049" in params and final == "h":
                self.clear_all()
                self.cx = 0
                self.cy = 0
            return
        parts = [int(p) if p.isdigit() else 0 for p in params.split(";")] if params else []
        p1 = parts[0] if len(parts) >= 1 and parts[0] else 1
        p2 = parts[1] if len(parts) >= 2 and parts[1] else 1
        if final in ("H", "f"):
            self.cy = max(0, min(self.rows - 1, p1 - 1))
            self.cx = max(0, min(self.cols - 1, p2 - 1))
        elif final == "A":
            self.cy = max(0, self.cy - p1)
        elif final == "B":
            self.cy = min(self.rows - 1, self.cy + p1)
        elif final == "C":
            self.cx = min(self.cols - 1, self.cx + p1)
        elif final == "D":
            self.cx = max(0, self.cx - p1)
        elif final == "G":
            self.cx = max(0, min(self.cols - 1, p1 - 1))
        elif final == "J":
            mode = parts[0] if parts else 0
            if mode in (2, 3):
                self.clear_all()
            elif mode == 0:
                for x in range(self.cx, self.cols):
                    self.grid[self.cy][x] = " "
                for y in range(self.cy + 1, self.rows):
                    self.grid[y] = [" " for _ in range(self.cols)]
        elif final == "K":
            mode = parts[0] if parts else 0
            if mode == 0:
                for x in range(self.cx, self.cols):
                    self.grid[self.cy][x] = " "
            elif mode == 1:
                for x in range(0, min(self.cx + 1, self.cols)):
                    self.grid[self.cy][x] = " "
            elif mode == 2:
                self.grid[self.cy] = [" " for _ in range(self.cols)]

    def text(self) -> str:
        return "\n".join("".join(row) for row in self.grid)


class PtySession:
    def __init__(
        self,
        argv: list[str],
        env: dict[str, str],
        cols: int,
        rows: int,
        transcript: Path,
    ) -> None:
        self.cols = cols
        self.rows = rows
        self.screen = VtScreen(cols, rows)
        self.transcript = transcript
        self.raw = bytearray()
        self.events: list[dict[str, object]] = [
            {"offset": 0, "cols": cols, "rows": rows, "argv": argv}
        ]
        master, slave = pty.openpty()
        winsize = struct.pack("HHHH", rows, cols, 0, 0)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, winsize)
        self.master = master
        self.proc = subprocess.Popen(
            argv,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            env=env,
            preexec_fn=os.setsid,
            close_fds=True,
        )
        os.close(slave)
        os.set_blocking(self.master, False)

    def drain(self, timeout: float = 0.05) -> None:
        deadline = time.monotonic() + timeout
        while True:
            rem = max(0.0, deadline - time.monotonic())
            r, _, _ = select.select([self.master], [], [], rem)
            if not r:
                break
            try:
                chunk = os.read(self.master, 65536)
            except OSError:
                break
            if not chunk:
                break
            self.raw.extend(chunk)
            self.screen.feed(chunk)

    def wait_for(self, needles: list[str], timeout: float = 8.0) -> str:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            self.drain(0.08)
            txt = self.screen.text()
            if all(needle in txt for needle in needles):
                # Allow any trailing frame bytes to settle.
                self.drain(0.06)
                txt = self.screen.text()
                if all(needle in txt for needle in needles):
                    self.events.append({"offset": len(self.raw), "frame_contains": needles})
                    return txt
        raise AssertionError(
            f"Timed out waiting for {needles!r}.\nCurrent screen ({self.cols}x{self.rows}):\n{self.screen.text()}"
        )

    def send(self, keys: str, settle: float = 0.06) -> None:
        self.events.append({"offset": len(self.raw), "keys": keys})
        os.write(self.master, keys.encode("utf-8"))
        time.sleep(settle)
        self.drain(0.06)

    def resize(self, cols: int, rows: int) -> None:
        self.events.append({"offset": len(self.raw), "cols": cols, "rows": rows})
        self.cols = cols
        self.rows = rows
        self.screen.resize(cols, rows)
        winsize = struct.pack("HHHH", rows, cols, 0, 0)
        fcntl.ioctl(self.master, termios.TIOCSWINSZ, winsize)
        try:
            os.killpg(os.getpgid(self.proc.pid), signal.SIGWINCH)
        except ProcessLookupError:
            pass
        time.sleep(0.12)
        self.drain(0.12)

    def close(self, timeout: float = 5.0) -> int:
        if self.master < 0:
            return self.proc.returncode
        try:
            code = self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(os.getpgid(self.proc.pid), signal.SIGKILL)
            except ProcessLookupError:
                pass
            code = self.proc.wait(timeout=2.0)
        finally:
            self.drain()
            os.close(self.master)
            self.master = -1
        self.transcript.with_suffix(".vt.gz").write_bytes(gzip.compress(self.raw, mtime=0))
        self.events.append({"offset": len(self.raw), "exit_code": code})
        self.transcript.with_suffix(".json").write_text(
            json.dumps(self.events, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
        return code


def populate_calendar_vault(vault_dir: Path, mcbtodo_bin: Path, env: dict[str, str]) -> None:
    project_dir = vault_dir / "projects" / "phase3"
    tasks_dir = project_dir / "tasks"
    calendar_dir = vault_dir / "calendar"
    tasks_dir.mkdir(parents=True, exist_ok=True)
    calendar_dir.mkdir(parents=True, exist_ok=True)
    (project_dir / "project.md").write_text(
        """---
schema: mcbtodo.project/v1
id: 10000000-0000-4000-8000-000000000058
status: active
active_period:
  kind: date_span
  start: 2026-11-20
  through: 2026-12-15
deadline:
  kind: date
  value: 2026-11-29
---
# 日历工作区 Phase 3
""",
        encoding="utf-8",
    )
    (tasks_dir / "daily-template.md").write_text(
        """---
schema: mcbtodo.task/v1
id: 20000000-0000-4000-8000-000000000099
project_id: 10000000-0000-4000-8000-000000000058
status: todo
recurrence:
  start: "2026-11-29"
  through: "2026-11-29"
  frequency: daily
  interval: 1
  dst:
    gap: skip
    fold: earlier
---

# 核对未定时任务 Checklist

每日检查。
""",
        encoding="utf-8",
    )
    (calendar_dir / "standup.md").write_text(
        """---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000058
when:
  kind: date_time_span
  start: "2026-11-29T09:30:00+08:00"
  end: "2026-11-29T10:30:00+08:00"
  timezone: Asia/Shanghai
availability: busy
---
# 今日站会 Standup
""",
        encoding="utf-8",
    )
    (calendar_dir / "cross-month.md").write_text(
        """---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000059
when:
  kind: date_span
  start: 2026-11-29
  through: 2026-12-01
availability: busy
---
# 跨月里程碑 Review
""",
        encoding="utf-8",
    )
    (calendar_dir / "dec-sync.md").write_text(
        """---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000060
when:
  kind: date_time_span
  start: "2026-12-01T14:00:00+08:00"
  end: "2026-12-01T15:30:00+08:00"
  timezone: Asia/Shanghai
availability: busy
---
# 架构评审 Sync
""",
        encoding="utf-8",
    )
    (calendar_dir / "nov-busy.md").write_text(
        """---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000061
when:
  kind: date_span
  start: 2026-11-25
  through: 2026-11-25
availability: busy
---
# 校园活动 Campus
""",
        encoding="utf-8",
    )
    if TODAY.isoformat() != FIXTURE_TODAY:
        (calendar_dir / "today-check.md").write_text(
            f"""---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000062
when:
  kind: date_span
  start: {TODAY}
  through: {TODAY}
availability: busy
---
# 复验今日 Replay today
""",
            encoding="utf-8",
        )
    # Materialize the recurring task occurrence via the real CLI so its UUID is authoritative!
    mat = subprocess.run(
        [
            str(mcbtodo_bin),
            "--vault",
            str(vault_dir),
            "--timezone",
            "Asia/Shanghai",
            "vault",
            "materialize-task-occurrences",
            "--template",
            "20000000-0000-4000-8000-000000000099",
            "--from",
            "2026-11-29",
            "--through",
            "2026-11-29",
        ],
        env=env,
        capture_output=True,
        text=True,
    )
    if mat.returncode != 0:
        raise RuntimeError(f"materialize failed ({mat.returncode}): {mat.stdout}\n{mat.stderr}")
    val = subprocess.run(
        [str(mcbtodo_bin), "--vault", str(vault_dir), "--timezone", "Asia/Shanghai", "validate"],
        env=env,
        capture_output=True,
        text=True,
    )
    if val.returncode != 0:
        raise RuntimeError(f"validate failed ({val.returncode}): {val.stdout}\n{val.stderr}")


def write_config(home: Path, theme: str = "default") -> None:
    cfg = home / ".config" / "mcbtodo" / "config.toml"
    cfg.parent.mkdir(parents=True, exist_ok=True)
    os.chmod(cfg.parent, 0o700)
    cfg.write_text(
        f'timezone = "Asia/Shanghai"\nhome_view = "month"\ntui_theme = "{theme}"\n',
        encoding="utf-8",
    )
    os.chmod(cfg, 0o600)


def run_suite_for_mode(
    mode: str,
    mcbtodo_bin: Path,
    daemon_bin: Path,
    frames_out: dict[str, str],
    results_out: list[dict[str, object]],
    transcripts: Path,
) -> None:
    with (
        tempfile.TemporaryDirectory(prefix=f"mcbtodo-cal-{mode}-", dir="/tmp") as tmp,
        contextlib.ExitStack() as cleanup,
    ):
        tmp_path = Path(tmp)
        home = tmp_path / "home"
        home.mkdir(mode=0o700)
        base_env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "XDG_RUNTIME_DIR": str(tmp_path / "run"),
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "LC_ALL": "C.UTF-8",
        }
        Path(base_env["XDG_RUNTIME_DIR"]).mkdir(mode=0o700)
        for d in (base_env["XDG_CONFIG_HOME"], base_env["XDG_DATA_HOME"], base_env["XDG_STATE_HOME"]):
            Path(d).mkdir(parents=True, exist_ok=True)

        def launch(name: str, start: str, env: dict[str, str], cols: int, rows: int) -> PtySession:
            sess = PtySession(
                base_cmd + ["--date", start], env, cols, rows, transcripts / f"{mode}_{name}"
            )
            cleanup.callback(sess.close, timeout=0.25)
            return sess

        if mode == "standalone":
            vault_dir = tmp_path / "vault"
            vault_dir.mkdir(mode=0o700)
            populate_calendar_vault(vault_dir, mcbtodo_bin, base_env)
            write_config(home, "default")
            base_cmd = [
                str(mcbtodo_bin),
                "--vault",
                str(vault_dir),
                "--timezone",
                "Asia/Shanghai",
                "tui",
            ]
        else:
            init = subprocess.run(
                [str(mcbtodo_bin), "init"],
                env=base_env,
                capture_output=True,
                text=True,
            )
            assert init.returncode == 0, f"init failed: {init.stdout}\n{init.stderr}"
            vault_dir = home / ".mcbtodo" / "vault"
            populate_calendar_vault(vault_dir, mcbtodo_bin, base_env)
            write_config(home, "default")
            daemon_log = cleanup.enter_context(
                (transcripts / "daemon.log").open("w", encoding="utf-8")
            )
            daemon_proc = subprocess.Popen(
                [str(daemon_bin)],
                env=base_env,
                stdout=daemon_log,
                stderr=subprocess.STDOUT,
                text=True,
            )

            def stop_daemon() -> None:
                daemon_proc.terminate()
                try:
                    daemon_proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    daemon_proc.kill()
                    daemon_proc.wait(timeout=2)

            cleanup.callback(stop_daemon)
            # Wait for daemon socket to accept calendar --daemon.
            ready = False
            for _ in range(60):
                probe = subprocess.run(
                    [
                        str(mcbtodo_bin),
                        "calendar",
                        "--daemon",
                        "--date",
                        "2026-12-01",
                        "--json",
                    ],
                    env=base_env,
                    capture_output=True,
                    text=True,
                )
                if probe.returncode == 0 and "跨月里程碑 Review" in probe.stdout:
                    ready = True
                    break
                time.sleep(0.1)
            if not ready:
                raise RuntimeError(
                    f"Daemon readiness failed ({probe.returncode}): {probe.stdout}\n{probe.stderr}"
                    f"\nSee {daemon_log.name}"
                )
            base_cmd = [str(mcbtodo_bin), "--timezone", "Asia/Shanghai", "tui"]

        # --- Case 1: Calendar Home at 100x30 (Default + NO_COLOR + HighContrast) ---
        for style_label, theme_name, no_color in [
            ("default", "default", False),
            ("no_color", "default", True),
            ("high_contrast", "high-contrast", False),
        ]:
            write_config(home, theme_name)
            env = dict(base_env)
            if no_color:
                env["NO_COLOR"] = "1"
            sess = launch(f"home_100x30_{style_label}", FIXTURE_TODAY, env, 100, 30)
            f_home = sess.wait_for(
                [
                    "2026-11-29 Sun",
                    "[t Today]",
                    "[Month(m)]",
                    ">[29*]" if TODAY.isoformat() == FIXTURE_TODAY else ">29*",
                    "今日站会 Standup",
                    "跨月里程碑 Review",
                    "Tasks & Due",
                    "核对未定时任务",
                    "Ongoing",
                ]
            )
            if no_color:
                assert not sess.screen.saw_color_sgr, (
                    f"{mode}/{style_label}: NO_COLOR emitted ANSI color SGR codes!"
                )
                assert sess.screen.saw_sgr_bold_or_rev, (
                    f"{mode}/{style_label}: NO_COLOR missing bold/reverse modifiers"
                )
            else:
                assert sess.screen.saw_color_sgr, (
                    f"{mode}/{style_label}: expected ANSI color SGR codes"
                )
            frames_out[f"{mode}_home_100x30_{style_label}"] = f_home

            # Move left 4 days -> 2026-11-25 (Selected != Today).
            sess.send("hhhh")
            f_moved = sess.wait_for(
                [
                    ">25*" if TODAY.isoformat() != "2026-11-25" else ">[25*]",
                    "[29*]" if TODAY.isoformat() == FIXTURE_TODAY else "29*",
                    "校园活动 Campus",
                    "2026-11-25 Wed",
                ]
            )
            if style_label == "no_color":
                frames_out[f"{mode}_home_100x30_no_color_selected_vs_today"] = f_moved

            # Switch Day -> Week -> Month (3 keys each) preserving 2026-11-25 anchor.
            sess.send(" ud")
            f_day = sess.wait_for(["[Day(d)]", "2026-11-25 Wed", "校园活动 Campus"])
            sess.send(" uw")
            f_week = sess.wait_for(["[Week(w)]", "2026-11-25 Wed"])
            sess.send(" um")
            f_month = sess.wait_for(["[Month(m)]", "2026-11-25 Wed", "25*"])
            if style_label == "default":
                frames_out[f"{mode}_switch_day_100x30"] = f_day
                frames_out[f"{mode}_switch_week_100x30"] = f_week
                frames_out[f"{mode}_switch_month_100x30"] = f_month

            # Jump back to Today with `t`.
            sess.send("t")
            frames_out[f"{mode}_today_100x30_{style_label}"] = sess.wait_for(
                [
                    f"{TODAY} {TODAY:%a} · Today",
                    f">[{TODAY:%d}*]",
                    "今日站会 Standup" if TODAY.isoformat() == FIXTURE_TODAY else "复验今日 Replay today",
                ]
            )
            sess.send("q")
            rc = sess.close()
            assert rc == 0, f"{mode}/{style_label} exit code {rc}"
            results_out.append(
                {"mode": mode, "case": f"home_100x30_{style_label}", "exit_code": rc}
            )

        # --- Case 2: Cross-month -> Agenda -> Detail -> Menu -> Layered Esc + #49 regression ---
        write_config(home, "default")
        sess = launch("cross_month_and_49_100x30", "2026-11-30", base_env, 100, 30)
        sess.wait_for(["2026-11-30 Mon"])
        sess.send("l")  # Cross into 2026-12-01
        f_dec1 = sess.wait_for(["2026-12-01 Tue", "架构评审 Sync", "跨月里程碑 Review"])
        frames_out[f"{mode}_cross_month_100x30"] = f_dec1

        sess.send("\r")  # Month -> Agenda
        sess.wait_for(["▶Agenda · 2026-12-01 Tue", "Esc Month"])
        sess.send("j")  # Select 2nd item (cross-month event)
        sess.send("\r")  # Open Detail
        f_detail = sess.wait_for(
            [
                "▶Detail · 2026-12-01",
                "跨月里程碑 Review",
                "2026-11-29 → 2026-12-01",
                "40000000-0000-4000-8000-000000000059",
                "Esc Agenda",
            ]
        )
        frames_out[f"{mode}_cross_month_detail_100x30"] = f_detail

        # Open and close Space menu; must remain on Detail!
        sess.send(" ")
        frames_out[f"{mode}_detail_menu_100x30"] = sess.wait_for(["Actions"])
        sess.send("\x1b")
        returned = sess.wait_for(
            ["▶Detail · 2026-12-01", "40000000-0000-4000-8000-000000000059"]
        )
        assert "Actions" not in returned, returned
        frames_out[f"{mode}_detail_after_menu_esc_100x30"] = returned

        # Close Detail -> Agenda (2nd item still focused) -> reopen Detail -> Esc -> Esc -> Month.
        sess.send("\x1b")
        sess.wait_for(["▶Agenda · 2026-12-01 Tue", "› * 跨月里程碑 Review", "Esc Month"])
        sess.send("\r")
        frames_out[f"{mode}_reopened_detail_100x30"] = sess.wait_for(
            ["▶Detail · 2026-12-01", "40000000-0000-4000-8000-000000000059"]
        )
        sess.send("\x1b")
        sess.wait_for(["▶Agenda · 2026-12-01 Tue", "Esc Month"])
        sess.send("\x1b")
        frames_out[f"{mode}_month_after_agenda_esc_100x30"] = sess.wait_for(
            ["▶2026-12", "2026-12-01 Tue", "› * 跨月里程碑 Review"]
        )
        sess.send("\t")
        frames_out[f"{mode}_agenda_after_tab_100x30"] = sess.wait_for(
            ["▶Agenda · 2026-12-01 Tue", "› * 跨月里程碑 Review", "Esc Month"]
        )
        sess.send("\x1b")

        # #49 regression: Week -> Day -> Agenda -> Esc -> Esc
        sess.send(" uw")
        sess.wait_for(["[Week(w)]", "2026-12-01 Tue"])
        sess.send("\r")
        sess.wait_for(["[Day(d)]", "Esc Week"])
        sess.send("\r")
        sess.wait_for(["Esc Day"])
        sess.send("\x1b")
        sess.wait_for(["[Day(d)]", "Esc Week"])
        sess.send("\x1b")
        sess.wait_for(["[Week(w)]", "2026-12-01 Tue"])

        # #49 regression: Esc dismisses the menu, clears the range, then pops the view.
        sess.send(" um")
        sess.wait_for(["[Month(m)]", "2026-12-01 Tue"])
        sess.send("vh\r")
        sess.wait_for(["Esc clear"])
        sess.send(" ")
        frames_out[f"{mode}_range_menu_100x30"] = sess.wait_for(["Actions"])
        sess.send("\x1b")
        range_after_menu = sess.wait_for(["Esc clear"])
        assert "Actions" not in range_after_menu, range_after_menu
        frames_out[f"{mode}_range_after_menu_esc_100x30"] = range_after_menu
        sess.send("\x1b")
        frames_out[f"{mode}_range_after_selection_esc_100x30"] = sess.wait_for(["Esc Month"])
        sess.send("\x1b")
        frames_out[f"{mode}_range_after_back_esc_100x30"] = sess.wait_for(["▶2026-11"])

        # #49 regression: Direct Agenda Esc resets row without exiting, then root Month Esc + q.
        sess.send(" ua")
        sess.wait_for(["[Agenda]"])
        sess.send("j\x1b")
        sess.wait_for(["[Agenda]"])
        sess.send(" um")
        sess.wait_for(["[Month(m)]"])
        sess.send("\x1b")
        sess.wait_for(["[Month(m)]"])
        sess.send("q")
        rc = sess.close()
        assert rc == 0, f"{mode}/cross_month exit code {rc}"
        results_out.append({"mode": mode, "case": "cross_month_and_49_100x30", "exit_code": rc})

        # --- Case 3: Dynamic Layout Resize 110x52 -> 28x6 -> 110x52 (NO_COLOR) ---
        env_nc = dict(base_env)
        env_nc["NO_COLOR"] = "1"
        sess = launch("dynamic_resize", "2026-12-01", env_nc, 110, 52)
        f_110_home = sess.wait_for(["Scope", "▶2026-12", "架构评审 Sync", "跨月里程碑 Review"])
        frames_out[f"{mode}_dynamic_110x52_home"] = f_110_home

        sess.send("\rj\r")  # Agenda -> 2nd item -> Detail
        f_110_detail = sess.wait_for(
            [
                "Scope",
                "▶Detail · 2026-12-01",
                "跨月里程碑 Review",
                "40000000-0000-4000-8000-000000000059",
                "Esc Agenda",
            ]
        )
        frames_out[f"{mode}_dynamic_110x52_detail_before"] = f_110_detail

        # Resize live: 110x52 -> 28x6
        sess.resize(28, 6)
        f_28_detail = sess.wait_for(["Detail  2026-12-01", "跨月里程碑", "Esc Agenda"])
        frames_out[f"{mode}_dynamic_28x6_detail_mid"] = f_28_detail

        # Resize live: 28x6 -> 110x52
        sess.resize(110, 52)
        f_110_after = sess.wait_for(
            [
                "Scope",
                "▶Detail · 2026-12-01",
                "跨月里程碑 Review",
                "40000000-0000-4000-8000-000000000059",
                "Esc Agenda",
            ]
        )
        frames_out[f"{mode}_dynamic_110x52_detail_after"] = f_110_after
        assert not sess.screen.saw_color_sgr, f"{mode}/dynamic: NO_COLOR emitted color SGR"

        # Esc -> Agenda -> Esc -> Month -> q
        sess.send("\x1b")
        frames_out[f"{mode}_dynamic_110x52_agenda_after_esc"] = sess.wait_for(
            ["▶Agenda · 2026-12-01 Tue", "› * 跨月里程碑 Review", "Esc Month"]
        )
        sess.send("\x1b")
        frames_out[f"{mode}_dynamic_110x52_month_after_esc"] = sess.wait_for(
            ["▶2026-12", "2026-12-01 Tue", "› * 跨月里程碑 Review"]
        )
        sess.send("q")
        rc = sess.close()
        assert rc == 0, f"{mode}/dynamic exit code {rc}"
        results_out.append({"mode": mode, "case": "dynamic_resize_110x52_28x6_110x52", "exit_code": rc})

        # --- Case 4: Narrow 28x6 Pure Keyboard Full Return (NO_COLOR) ---
        sess = launch("narrow_full_return", "2026-11-30", env_nc, 28, 6)
        sess.wait_for(["Mon 30"])
        sess.send("l")
        f_28_month = sess.wait_for(["Tue 01*"])
        frames_out[f"{mode}_narrow_28x6_month"] = f_28_month

        sess.send("\r")
        f_28_agenda = sess.wait_for(["Agenda  2026-12-01", "Esc Month"])
        frames_out[f"{mode}_narrow_28x6_agenda"] = f_28_agenda

        sess.send("j\r")
        f_28_det = sess.wait_for(["Detail  2026-12-01", "跨月里程碑", "Esc Agenda"])
        frames_out[f"{mode}_narrow_28x6_detail"] = f_28_det

        sess.send("\x1b")
        sess.wait_for(["Agenda  2026-12-01", "Esc Month"])
        sess.send("\x1b")
        sess.wait_for(["Month  2026-12-01", "Tue 01*"])
        sess.send("\x1b")  # Extra Esc at root Month must stay alive
        sess.wait_for(["Month  2026-12-01", "Tue 01*"])
        sess.send("q")
        rc = sess.close()
        assert rc == 0, f"{mode}/narrow_28x6 exit code {rc}"
        assert not sess.screen.saw_color_sgr, f"{mode}/narrow_28x6: NO_COLOR emitted color SGR"
        results_out.append({"mode": mode, "case": "narrow_28x6_full_return", "exit_code": rc})


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    repo = Path(sys.argv[1]).resolve()
    bin_dir = Path(sys.argv[2]).resolve()
    out_dir = Path(sys.argv[3]).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    mcbtodo_bin = bin_dir / "mcbtodo"
    daemon_bin = bin_dir / "mcbtodo-daemon"
    assert mcbtodo_bin.is_file(), f"Missing {mcbtodo_bin}"
    assert daemon_bin.is_file(), f"Missing {daemon_bin}"

    frames: dict[str, str] = {}
    results: list[dict[str, object]] = []
    transcripts = out_dir / "transcripts"
    transcripts.mkdir(parents=True, exist_ok=True)
    for mode in ("standalone", "daemon"):
        run_suite_for_mode(mode, mcbtodo_bin, daemon_bin, frames, results, transcripts)

    frames_dir = out_dir / "frames"
    frames_dir.mkdir(parents=True, exist_ok=True)
    for name, content in sorted(frames.items()):
        (frames_dir / f"{name}.txt").write_text(content + "\n", encoding="utf-8")

    summary = {
        "repo": str(repo),
        "source_sha": subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"], text=True).strip(),
        "today": TODAY.isoformat(),
        "mcbtodo_sha256": sha256_file(mcbtodo_bin),
        "daemon_sha256": sha256_file(daemon_bin),
        "results": results,
        "frame_count": len(frames),
    }
    (out_dir / "pty-summary.json").write_text(
        json.dumps(summary, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print(json.dumps(summary, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
