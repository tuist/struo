#!/usr/bin/env python3
"""Print medians and ranges from a run directory's samples.jsonl as Markdown.

usage: summarize.py RUN_DIR
"""
import json
import statistics
import sys
from collections import defaultdict
from datetime import datetime
from pathlib import Path

run = Path(sys.argv[1])
samples = [json.loads(line) for line in (run / "samples.jsonl").open()]
groups = defaultdict(list)
for sample in samples:
    if sample["scenario"] != "remote-seed":
        groups[(sample["project"], sample["scenario"], sample["tool"])].append(sample)

summary = {}
print("| Project | Scenario | Tool | Median | Min | Max | Rounds | Crates downloaded | Shared cache down |")
print("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
for (project, scenario, tool), group in groups.items():
    seconds = [s["seconds"] for s in group]
    crates = sorted({s["downloaded_crates"] for s in group if s["downloaded_crates"] is not None})
    down = [s["proxy_down_bytes"] for s in group if "proxy_down_bytes" in s]
    entry = {
        "median_s": round(statistics.median(seconds), 3),
        "min_s": min(seconds),
        "max_s": max(seconds),
        "rounds": len(seconds),
        "downloaded_crates": crates,
        "median_proxy_down_mb": round(statistics.median(down) / 1e6, 1) if down else None,
    }
    summary.setdefault(project, {}).setdefault(scenario, {})[tool] = entry
    print(
        f"| {project} | {scenario} | {tool} | {entry['median_s']:.2f}s | {entry['min_s']:.2f}s | "
        f"{entry['max_s']:.2f}s | {entry['rounds']} | {'/'.join(map(str, crates)) or 'n/a'} | "
        f"{str(entry['median_proxy_down_mb']) + ' MB' if down else 'n/a'} |"
    )


def overlap(session_dir):
    """When the first rustc started and how many started before the last archive download finished."""
    events = []
    for log in session_dir.glob("*.log"):
        for line in log.open():
            record = json.loads(line)
            fields = record.get("fields", {})
            stamp = datetime.fromisoformat(record["timestamp"].replace("Z", "+00:00")).timestamp()
            if fields.get("message") == "session started" and fields.get("command") == "build":
                events.append(("start", stamp))
            elif fields.get("message") == "spawning local command" and fields.get("program", "").endswith("/rustc"):
                events.append(("rustc", stamp))
            elif (
                fields.get("message") == "completed cacheable declared graph action"
                and fields.get("identifier", "").startswith("download:")
                and fields.get("cache") == "miss"
            ):
                events.append(("download", stamp))
    start = min((t for kind, t in events if kind == "start"), default=None)
    rustc = sorted(t for kind, t in events if kind == "rustc")
    downloads = sorted(t for kind, t in events if kind == "download")
    if start is None or not rustc or not downloads:
        return None
    return {
        "first_rustc_s": round(rustc[0] - start, 2),
        "last_download_s": round(downloads[-1] - start, 2),
        "rustc_started_before_last_download": sum(t < downloads[-1] for t in rustc),
    }


print()
print("| Project | Tool | Round | First rustc | Last archive download | rustc started before it |")
print("| --- | --- | --- | ---: | ---: | ---: |")
for sample in samples:
    if sample["scenario"] != "cold" or not sample["tool"].startswith("struo"):
        continue
    session_dir = run / "logs" / f"{sample['tool']}-sessions-{sample['project']}-cold-{sample['label']}"
    result = overlap(session_dir)
    if not result:
        continue
    summary[sample["project"]]["cold"][sample["tool"]].setdefault("overlap", []).append(result)
    print(
        f"| {sample['project']} | {sample['tool']} | {sample['label']} | {result['first_rustc_s']:.2f}s | "
        f"{result['last_download_s']:.2f}s | {result['rustc_started_before_last_download']} |"
    )
(run / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
