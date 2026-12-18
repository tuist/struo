"""Check managed-state resets and evictions for timed Codex edits, excluding seeds and restores."""
import argparse
import json
from datetime import datetime
from pathlib import Path


def sessions(route):
    for path in (route / "logs/struo/logs").glob("*.log"):
        with path.open() as log:
            start = None
            for line in log:
                event = json.loads(line)
                if event["fields"]["message"] == "session started":
                    start = datetime.fromisoformat(event["timestamp"])
                if start and event["fields"]["message"] == "session finished":
                    yield start, datetime.fromisoformat(event["timestamp"]), path


def audit(route):
    windows = list(sessions(route))
    for sample in sorted(route.glob("edit-*.execs.jsonl")):
        with sample.open() as commands:
            observed = [datetime.fromisoformat(json.loads(line)["utc"]) for line in commands]
        if not observed:
            raise ValueError(f"No sampled compiler commands for {sample}")
        first, last = min(observed), max(observed)
        matches = [path for start, end, path in windows if start <= first <= last <= end]
        if len(matches) != 1:
            raise ValueError(f"Expected one matching session for {sample}, found {len(matches)}")
        path = matches[0]
        ready, reset, evicted = {}, set(), set()
        with path.open() as log:
            for line in log:
                fields = json.loads(line)["fields"]
                message = fields["message"]
                if message == "local execution state ready":
                    ready[fields["family"]] = fields["retained_bytes"]
                elif message == "resetting local execution state":
                    reset.add(fields["family"])
                elif message == "reset timestamp-dependent compiler state":
                    reset.add(Path(fields["state"]).name)
                elif message == "evicting local execution state" and fields["reason"] == "disk_budget":
                    evicted.add(fields["family"])
        if not ready:
            raise ValueError(f"No managed compiler state logged in {path}")
        yield {
            "scenario": sample.name.split(".")[0],
            "session": path.stem,
            "families_committed": len(ready),
            "families_reset": len(reset.intersection(ready)),
            "budget_evictions": len(evicted),
            "sum_of_committed_bytes": sum(ready.values()),
        }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("route", type=Path, help="The incremental/ directory from an extracted warm-edit run")
    rows = list(audit(parser.parse_args().route))
    if not rows:
        parser.error("No edit samples found")
    print(json.dumps(rows, indent=2))
