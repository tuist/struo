import fcntl
import os
from pathlib import Path
import signal
import subprocess
import sys
import time


READY_SECONDS = 8
REFILL_SECONDS = 3
CANCEL_SECONDS = 2


def wait_until(condition, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if condition():
            return time.monotonic() < deadline
        time.sleep(0.02)
    return False


def marker(path):
    try:
        value = path.read_text()
    except FileNotFoundError:
        return None
    if value.endswith("\n"):
        return value.rstrip("\n")
    return None


def wait_for_marker(process, path, seconds):
    wait_until(lambda: marker(path) is not None or process.poll() is not None, seconds)
    return marker(path)


def running(pid):
    # An orphan can briefly remain as a zombie after Struo re-raises SIGINT.
    result = subprocess.run(
        ["ps", "-o", "stat=", "-p", str(pid)],
        capture_output=True,
        text=True,
        timeout=1,
    )
    stat = result.stdout.strip()
    return bool(stat) and not stat.startswith("Z")


def interrupt(process, slow_pid, next_pid):
    pids = (slow_pid, next_pid)
    if not all(running(pid) for pid in pids):
        raise RuntimeError(f"both held commands must be running before SIGINT: {pids}")
    process.send_signal(signal.SIGINT)
    if not wait_until(
        lambda: process.poll() is not None and not any(running(pid) for pid in pids),
        CANCEL_SECONDS,
    ):
        raise TimeoutError(f"Struo and both commands did not stop within {CANCEL_SECONDS}s of SIGINT")
    if process.returncode != -signal.SIGINT:
        raise RuntimeError(f"expected Struo to exit by SIGINT, got {process.returncode}")


def exercise(process, out, slow_gate, fast_gate, mode):
    slow = wait_for_marker(process, out / "slow.started", READY_SECONDS)
    if slow is None:
        raise TimeoutError("initial slow command did not start")
    # Let the fast command complete only after the slow command has started.
    fcntl.flock(fast_gate, fcntl.LOCK_UN)
    next_started = out / "next.started"
    next_process = wait_for_marker(process, next_started, REFILL_SECONDS)
    if mode == "cancel":
        if next_process is None:
            raise TimeoutError("later command did not start in the vacated slot")
        interrupt(process, int(slow), int(next_process))
        return 0

    slow_output = out / "slow.txt"
    failed_while_held = mode == "failure" and next_process is not None
    if failed_while_held:
        next_pid = int(next_process)
        if not wait_until(lambda: not running(next_pid), REFILL_SECONDS):
            raise TimeoutError("later command did not exit while the slow command was held")
        if not running(int(slow)):
            raise RuntimeError("initial command was not active when the later command exited")

    fcntl.flock(slow_gate, fcntl.LOCK_UN)
    status = process.wait(timeout=READY_SECONDS)
    if mode == "failure" or status == 0:
        overlapped = failed_while_held or next_started.stat().st_mtime_ns < slow_output.stat().st_mtime_ns
        print("overlapped" if overlapped else "ordered")
    return status


def run(workspace, struo, target, mode):
    spec_root = workspace.parent
    out = workspace / ".struo" / "out" / target
    (workspace / "next.input").write_text("invalid\n" if mode == "failure" else "next\n")
    # Lock immutable declared inputs; the commands never inspect sibling outputs.
    with (workspace / "slow.gate").open("wb") as slow_gate, (workspace / "fast.gate").open("wb") as fast_gate, (spec_root / "build.err").open("wb") as errors:
        fcntl.flock(slow_gate, fcntl.LOCK_EX)
        fcntl.flock(fast_gate, fcntl.LOCK_EX)
        process = subprocess.Popen(
            [struo, "--cpu-limit", "2", "--format", "json", "build", target],
            cwd=workspace,
            env=dict(os.environ, ROLLING_FIXTURE_MODE=mode, STRUO_CACHE_PROVIDER="local"),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=errors,
            start_new_session=True,
        )
        try:
            return exercise(process, out, slow_gate, fast_gate, mode)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=CANCEL_SECONDS)


raise SystemExit(run(Path(sys.argv[1]), *sys.argv[2:]))
