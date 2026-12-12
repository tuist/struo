import fcntl
import os
from pathlib import Path
import sys


def record_start(path, mode):
    value = "started" if mode == "product" else str(os.getpid())
    Path(path).write_text(value + "\n")


def hold(gate, output, value, *marker):
    with open(gate, "rb") as lock:
        if marker:
            mode, started = marker
            record_start(started, mode)
        fcntl.flock(lock, fcntl.LOCK_SH)
        Path(output).write_text(value + "\n")


def produce_next(source, output, started, mode):
    record_start(started, mode)
    value = Path(source).read_text()
    if value != "next\n":
        print(f"{source}: expected next", file=sys.stderr)
        raise SystemExit(23)
    Path(output).write_text(value)


def assemble(output, *inputs):
    Path(output).write_bytes(b"".join(Path(path).read_bytes() for path in inputs))


def emit(output, value):
    Path(output).write_text(value + "\n")


def derive(log, output, source):
    with open(log, "a") as runs:
        runs.write("derive\n")
    Path(output).write_bytes(b"derived-from-" + Path(source).read_bytes())


def read_twice(gate, started, output, source, *rest):
    # Signal that the first read is complete before waiting for the second.
    first = Path(source).read_bytes()
    Path(started).write_bytes(first)
    with open(gate, "rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_SH)
    second = Path(source).read_bytes()
    Path(output).write_bytes(first + second + b"".join(Path(path).read_bytes() for path in rest))


commands = {
    "hold": hold,
    "next": produce_next,
    "assemble": assemble,
    "emit": emit,
    "derive": derive,
    "read_twice": read_twice,
}
commands[sys.argv[1]](*sys.argv[2:])
