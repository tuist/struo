import fcntl
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time


READY_SECONDS = 30
BUILD_SECONDS = 45
REFILL_SECONDS = 3
CANCEL_SECONDS = 2


def wait_until(condition, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = condition()
        if value:
            return value if time.monotonic() < deadline else None
        time.sleep(0.02)
    return None


def marker(path):
    try:
        value = path.read_text()
    except FileNotFoundError:
        return None
    if value.endswith("\n"):
        return value.rstrip("\n")
    return None


def wait_for_marker(process, path, seconds):
    def observe():
        value = marker(path)
        if value is None and process.poll() is not None:
            raise RuntimeError(f"Struo exited {process.returncode} before writing {path.name}")
        return value

    return wait_until(observe, seconds)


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
    # Start the refill observation with the fast command finishing and the slow command held.
    fcntl.flock(fast_gate, fcntl.LOCK_UN)
    if wait_for_marker(process, out / "fast.txt", READY_SECONDS) is None:
        raise TimeoutError("initial fast command did not finish")
    next_started = out / "next.started"
    next_process = wait_for_marker(process, next_started, REFILL_SECONDS)
    if mode == "cancel":
        if next_process is None:
            raise TimeoutError("later command did not start in the vacated slot")
        interrupt(process, int(slow), int(next_process))
        return 0

    failed_while_held = mode == "failure" and next_process is not None
    if failed_while_held:
        next_pid = int(next_process)
        if not wait_until(lambda: not running(next_pid), REFILL_SECONDS):
            raise TimeoutError("later command did not exit while the slow command was held")
        if process.poll() is not None or not running(int(slow)):
            raise RuntimeError("Struo did not wait for the slow command to drain")

    fcntl.flock(slow_gate, fcntl.LOCK_UN)
    status = process.wait(timeout=REFILL_SECONDS if failed_while_held else BUILD_SECONDS)
    if mode == "product" and status == 0 and next_process is None:
        if next_started.stat().st_mtime_ns < (out / "slow.txt").stat().st_mtime_ns:
            raise TimeoutError("later command overlapped outside the refill bound")
    if mode == "failure" or status == 0:
        print("overlapped" if next_process is not None else "ordered")
    return status


def build_command(struo, target, slots):
    return [struo, "--cpu-limit", slots, "--format", "json", "build", target]


def build_env(mode):
    return dict(os.environ, ROLLING_FIXTURE_MODE=mode, STRUO_CACHE_PROVIDER="local")


def evict(path):
    # Remove the cached bytes after the build has accepted the cache hit.
    cache = Path(os.environ["XDG_CACHE_HOME"]) / "struo" / "cas"
    for result in (cache / "actions").rglob("*"):
        if not result.is_file():
            continue
        try:
            digest = json.loads(result.read_bytes()).get("outputs", {}).get(path)
        except ValueError:
            continue
        if digest:
            (cache / "cas" / digest[:2] / digest[2:]).unlink()
            return
    raise RuntimeError(f"no cached action result names {path}")


def repairs(workspace):
    try:
        return (workspace / "runs.log").read_text().count("derive\n") - 1
    except FileNotFoundError:
        return -1


def finished_action(line, identifier):
    return "finished declared action phases" in line and f"identifier={identifier}" in line.split()


def wait_for_fast_completion(process, log):
    def observe():
        while True:
            offset = log.tell()
            line = log.readline()
            if not line.endswith("\n"):
                log.seek(offset)
                break
            if finished_action(line, "fast"):
                return True
        if process.poll() is not None:
            raise RuntimeError(f"Struo exited {process.returncode} before the fast action finished")
        return False

    if not wait_until(observe, READY_SECONDS):
        raise TimeoutError("the fast action did not finish beside the active sibling")


def check_recovery_order(log):
    sibling_finished = False
    log.seek(0)
    for line in log:
        if finished_action(line, "sibling"):
            sibling_finished = True
        if "preparing declared graph action" in line and "identifier=consume" in line.split():
            if not sibling_finished:
                raise RuntimeError("the consumer started before the sibling finished")
            return
    raise RuntimeError("the consumer did not start")


def recover(workspace, struo, target, slots):
    spec_root = workspace.parent
    out = workspace / ".struo" / "out" / target
    round_input = workspace / "round.input"
    round_input.write_text("1\n")
    hold_path = workspace / "hold.gate"
    sibling_path = workspace / "sibling.gate"
    fast_path = workspace / "fast.gate"
    for gate in (hold_path, sibling_path, fast_path):
        gate.touch()
    log_path = spec_root / "build.err"
    with log_path.open("wb") as errors:
        subprocess.run(build_command(struo, target, slots), cwd=workspace, env=build_env("recovery"),
                       stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=errors,
                       timeout=BUILD_SECONDS, check=True)
    # Keep the derived output in place so the next build accepts its cache hit,
    # and remove outputs the next build writes so rolling admission can consider them.
    for name in ("hold.txt", "hold.started", "dropped.txt", "sibling.txt", "sibling.started", "fast.txt", "consumer.txt"):
        (out / name).unlink()
    round_input.write_text("2\n")
    actions_log = "struo::commands::graph::analysis::actions"
    # The observer reads literal field tokens from the subprocess's stderr trace.
    env = dict(build_env("recovery"), NO_COLOR="1", RUST_LOG=f"warn,{actions_log}=trace")
    with (
        hold_path.open("rb") as hold_gate,
        sibling_path.open("rb") as sibling_gate,
        fast_path.open("rb") as fast_gate,
        log_path.open("wb") as errors,
        log_path.open() as log,
    ):
        for gate in (hold_gate, sibling_gate, fast_gate):
            fcntl.flock(gate, fcntl.LOCK_EX)
        process = subprocess.Popen(build_command(struo, target, slots), cwd=workspace, env=env,
                                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=errors,
                                   start_new_session=True)
        try:
            if wait_for_marker(process, out / "hold.started", READY_SECONDS) is None:
                raise TimeoutError("held command did not start")
            evict(f".struo/out/{target}/derived.txt")
            fcntl.flock(hold_gate, fcntl.LOCK_UN)
            if wait_for_marker(process, out / "sibling.started", READY_SECONDS) is None:
                raise TimeoutError("sibling did not read the shared input")
            # Finish the fast action only after the sibling has read and is held.
            fcntl.flock(fast_gate, fcntl.LOCK_UN)
            if slots == "2":
                wait_for_fast_completion(process, log)
            fcntl.flock(sibling_gate, fcntl.LOCK_UN)
            status = process.wait(timeout=BUILD_SECONDS)
            if status == 0:
                check_recovery_order(log)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=READY_SECONDS)
    print(f"repairs={repairs(workspace)}")
    return status


def run(workspace, struo, target, mode):
    if mode.startswith("recovery-"):
        return recover(workspace, struo, target, mode.removeprefix("recovery-"))
    spec_root = workspace.parent
    out = workspace / ".struo" / "out" / target
    (workspace / "next.input").write_text("invalid\n" if mode == "failure" else "next\n")
    # Lock immutable declared inputs; the commands never inspect sibling outputs.
    with (workspace / "slow.gate").open("wb") as slow_gate, (workspace / "fast.gate").open("wb") as fast_gate, (spec_root / "build.err").open("wb") as errors:
        fcntl.flock(slow_gate, fcntl.LOCK_EX)
        fcntl.flock(fast_gate, fcntl.LOCK_EX)
        process = subprocess.Popen(
            build_command(struo, target, "2"),
            cwd=workspace,
            env=build_env(mode),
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
                process.wait(timeout=READY_SECONDS)


raise SystemExit(run(Path(sys.argv[1]), *sys.argv[2:]))
