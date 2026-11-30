# SPDX-License-Identifier: Apache-2.0
# /// script
# requires-python = ">=3.11"
# dependencies = ["pyte==0.8.2"]
# ///
import fcntl
import os
import select
import struct
import termios
import time
import pyte


def set_winsize(fd: int, rows: int, cols: int) -> None:
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))


def read_until(
    master_fd, stream, raw_log, screen, expected, duration
) -> None:
    deadline = time.monotonic() + duration
    start_length = len(raw_log)
    while True:
        frame = snapshot(screen)
        if len(raw_log) > start_length and expected and all(text in frame for text in expected):
            break
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        rlist, _, _ = select.select([master_fd], [], [], min(0.05, remaining))
        if not rlist:
            continue
        try:
            data = os.read(master_fd, 65536)
        except OSError:
            break
        if not data:
            break
        raw_log.extend(data)
        stream.feed(data)


def snapshot(screen: pyte.Screen) -> str:
    return "\n".join(line.rstrip() for line in screen.display)
