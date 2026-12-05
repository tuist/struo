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


commands = {"hold": hold, "next": produce_next, "assemble": assemble}
commands[sys.argv[1]](*sys.argv[2:])
