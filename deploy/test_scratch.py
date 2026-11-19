#!/usr/bin/env python3
"""A job's scratch directory and the processes it started do not outlive it."""

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
import extract  # noqa: E402


def dead(pid):
    """True once `pid` is gone. A zombie still answers to signal 0."""
    deadline = time.time() + 2
    while True:
        try:
            os.kill(pid, 0)
        except OSError:
            return True
        stat = Path(f"/proc/{pid}/stat")
        if not stat.exists():
            return True
        state = stat.read_text().rsplit(")", 1)[-1].split()[0]
        if state == "Z" and time.time() > deadline:
            return False
        if time.time() > deadline:
            return False
        time.sleep(0.05)


def test_timeout_kills_the_child_and_the_grandchild():
    with tempfile.TemporaryDirectory(prefix="dancho-ocr-") as work:
        pidfile = os.path.join(work, "pid")
        kidfile = os.path.join(work, "kid")
        script = (
            "import os, time\n"
            f"open({pidfile!r}, 'w').write(str(os.getpid()))\n"
            "pid = os.fork()\n"
            "if pid == 0:\n"
            f"    open({kidfile!r}, 'w').write(str(os.getpid()))\n"
            "    time.sleep(60)\n"
            "time.sleep(60)\n"
        )
        try:
            extract.run_bounded([sys.executable, "-c", script], timeout=1)
            raise SystemExit("the sleeper was not stopped")
        except subprocess.TimeoutExpired:
            pass
        for path in (pidfile, kidfile):
            pid = int(Path(path).read_text())
            if not dead(pid):
                raise SystemExit(f"{pid} was still running")


def test_files_written_beside_the_command_go_with_their_directory():
    with tempfile.TemporaryDirectory(prefix="dancho-ocr-") as work:
        code, out, err = extract.run_bounded(
            [sys.executable, "-c", "open('extra', 'w').write('x')"],
            timeout=10,
            cwd=work,
        )
        if code != 0:
            raise SystemExit(err)
        if not (Path(work) / "extra").exists():
            raise SystemExit(out)
        kept = work
    if Path(kept).exists():
        raise SystemExit(f"{kept} was left behind")


if __name__ == "__main__":
    test_files_written_beside_the_command_go_with_their_directory()
    test_timeout_kills_the_child_and_the_grandchild()
    print("ok")
