#!/usr/bin/env python3
"""Regenerate descriptive statistics and logged phase intervals from this run."""
import collections
import datetime
import json
from pathlib import Path
import statistics

ROOT = Path(__file__).resolve().parent


def records(path):
    return [json.loads(line) for line in path.read_text().splitlines() if line]


def instant(value):
    return datetime.datetime.fromisoformat(value.replace("Z", "+00:00"))


def action_kind(event):
    identifier = event["fields"].get("identifier", "")
    prefix, _, suffix = identifier.rpartition(":")
    return prefix if suffix.startswith(".struo/") else suffix


samples = records(ROOT / "samples.jsonl")
cells = collections.defaultdict(list)
for sample in samples:
    scenario = sample["scenario"]
    if scenario.startswith("noop-"):
        scenario = "warm-noop"
    elif scenario.startswith("edit-sequence-"):
        scenario = "warm-edit-sequence"
    cells[(sample["tool"], scenario)].append(sample)
summary = {"cells": [], "struo_sessions": []}
for (tool, scenario), group in cells.items():
    seconds = [s["elapsed_seconds"] for s in group if s["exit"] == 0]
    summary["cells"].append({
        "tool": tool, "scenario": scenario, "attempts": len(group),
        "successful_samples": len(seconds), "raw_seconds": [s["elapsed_seconds"] for s in group],
        "exit_codes": [s["exit"] for s in group],
        "median_seconds": statistics.median(seconds) if seconds else None,
        "min_seconds": min(seconds) if seconds else None,
        "max_seconds": max(seconds) if seconds else None,
    })
for path in sorted((ROOT / "struo/state/struo/logs").glob("*.log")):
    events = records(path)
    start = next((e for e in events if e["fields"].get("message") == "session started"), None)
    if start is None or start["fields"].get("command") != "build":
        continue
    started = instant(start["timestamp"])
    sample = next((s for s in samples if s["tool"] == "struo" and
                   instant(s["start_utc"]) <= started <= instant(s["end_utc"])), None)
    if sample is None:
        continue
    completed = [e for e in events if e["fields"].get("message") == "completed cacheable declared graph action"]
    counts = collections.Counter((action_kind(e), e["fields"].get("cache")) for e in completed)
    session = {"scenario": sample["scenario"], "log": str(path.relative_to(ROOT)),
               "completed_action_counts": [{"kind": k, "cache": c, "count": n}
                                           for (k, c), n in sorted(counts.items())]}
    root_id = "cargo_codex_cli_bin_codex:rustc"
    spawn = next((e for e in events if e["fields"].get("message") == "spawning local command" and
                  e.get("span", {}).get("identifier") == root_id), None)
    done = next((e for e in events if e["fields"].get("message") == "local command finished" and
                 e.get("span", {}).get("identifier") == root_id), None)
    cached = next((e for e in completed if e["fields"].get("identifier") == root_id), None)
    end = next((e for e in events if e["fields"].get("message") == "session finished"), None)
    if all([spawn, done, cached, end]):
        times = [started] + [instant(e["timestamp"]) for e in [spawn, done, cached, end]]
        session["root_phase_seconds"] = dict(zip(
            ["before_root_command", "root_command_including_link", "after_command_to_action_complete", "tail"],
            [(right - left).total_seconds() for left, right in zip(times, times[1:])]))
    session["capture_reservations"] = [e["fields"] for e in events if
        e["fields"].get("message") == "capturing local output with budgeted compression"]
    session["download_stalls"] = dict(collections.Counter(e["fields"].get("phase") for e in events if
        e["fields"].get("message") == "artifact download stalled"))
    session["download_retry_count"] = sum(e["fields"].get("message") == "retrying stalled artifact download"
                                           for e in events)
    session["graph_events"] = [
        {"seconds_since_session_start": (instant(e["timestamp"]) - started).total_seconds(), **e["fields"]}
        for e in events if e["fields"].get("message") in (
            "read stored deferred graph", "reused the settled graph",
            "building graph target through Starlark analysis")
    ]
    summary["struo_sessions"].append(session)
(ROOT / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
print(json.dumps(summary, indent=2))
