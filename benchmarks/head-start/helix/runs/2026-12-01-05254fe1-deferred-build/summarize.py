#!/usr/bin/env python3
import csv
import datetime
import gzip
import json
import pathlib
import statistics
import sys
from collections import defaultdict


def summary(values):
    values = sorted(values)
    p95 = f", p95 {values[(95 * len(values) + 99) // 100 - 1]:.3f}" if len(values) >= 20 else ""
    return f"n={len(values)}, median {statistics.median(values):.3f}{p95}, range {values[0]:.3f}–{values[-1]:.3f}"


def timing(raw):
    cells = defaultdict(list)
    pairs = defaultdict(dict)
    for row in csv.DictReader((raw / "samples.tsv").open(), delimiter="\t"):
        scenario, tool, elapsed = row["scenario"], row["tool"], float(row["wall_s"])
        if row["status"] != "0":
            print("failed", scenario, row["round"], tool, elapsed, row["status"])
            continue
        cells[scenario, tool].append(elapsed)
        pairs[scenario, row["round"]][tool] = elapsed
    for key, values in cells.items():
        print(*key, summary(values))
    ratios = defaultdict(list)
    for (scenario, _), pair in pairs.items():
        if pair.keys() == {"cargo", "struo"}:
            ratios[scenario].append(pair["struo"] / pair["cargo"])
    for scenario, values in ratios.items():
        print(scenario, "paired Struo/Cargo", summary(values))


def trace(path):
    with gzip.open(path, "rt") as file:
        events = sorted(
            ((datetime.datetime.fromisoformat(item["timestamp"]), item["fields"])
             for line in file
             if (item := json.loads(line)) and "timestamp" in item),
            key=lambda event: event[0],
        )
    if not events:
        return
    first = events[0][0]
    commands = [t for t, fields in events if fields.get("message") == "spawning local command"]
    end = commands[0] if commands else events[-1][0]
    totals = defaultdict(int)
    starts = {}
    for stamp, fields in events:
        if stamp > end:
            break
        message = fields.get("message")
        if message == "deferred callback phases":
            key = fields["implementation"]
            for phase in ("convert_us", "callback_us", "output_json_us", "output_graph_us"):
                totals[key, phase] += fields[phase]
            totals[key, "requests"] += 1
        elif message == "deferred callback checkpoint":
            phase, kind = fields["phase"].rsplit("-", 1)
            key = (fields["request"], phase)
            if kind == "start":
                starts[key] = stamp
            elif key in starts:
                totals["checkpoint", phase] += round((stamp - starts.pop(key)).total_seconds() * 1e6)
        elif message in ("deferred application phases", "deferred worker phases"):
            for phase, value in fields.items():
                if phase.endswith("_us"):
                    totals[message, phase] += value
    print(path, "first command" if commands else "no command; last log", f"{(end - first).total_seconds():.3f}s")
    for (group, phase), value in sorted(totals.items()):
        print(group, phase, value if phase == "requests" else f"{value / 1e6:.3f}s")


for arg in sys.argv[1:]:
    path = pathlib.Path(arg)
    if path.is_dir():
        print(path)
        timing(path)
    else:
        trace(path)
