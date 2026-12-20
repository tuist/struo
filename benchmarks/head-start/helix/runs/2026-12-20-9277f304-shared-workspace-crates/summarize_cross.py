#!/usr/bin/env python3
"""Summarize cross.py samples: medians per tool and scenario, paired ratios."""
import json, statistics, sys

samples = json.load(open(sys.argv[1]))
by = {}
for s in samples:
    if s["round"] == 0:
        continue
    assert s["exit"] == 0, s
    by.setdefault((s["scenario"], s["tool"]), {})[s["round"]] = s["seconds"]
    by.setdefault(("total", s["tool"]), {}).setdefault(s["round"], 0)
    by[("total", s["tool"])][s["round"]] += s["seconds"]


def ratio(scenario, a, b):
    left, right = by[(scenario, a)], by[(scenario, b)]
    values = [left[r] / right[r] for r in left if r in right]
    return f"{statistics.median(values):.3f} ({min(values):.3f} to {max(values):.3f})"


print("| Scenario | n | Cargo median | Base median | Patched median | patched / base | patched / Cargo | base / Cargo |")
print("| --- | --- | --- | --- | --- | --- | --- | --- |")
for scenario in ("second-checkout", "first-core-edit", "total"):
    medians = {tool: statistics.median(by[(scenario, tool)].values()) for tool in ("cargo", "base", "patched")}
    n = len(by[(scenario, "patched")])
    print(f"| {scenario} | {n} | {medians['cargo']:.3f} s | {medians['base']:.3f} s | {medians['patched']:.3f} s "
          f"| {ratio(scenario, 'patched', 'base')} | {ratio(scenario, 'patched', 'cargo')} | {ratio(scenario, 'base', 'cargo')} |")
for s in samples:
    if "outputs" in s:
        print(s["tool"], s["round"], f"{s['same_as_seed']}/{s['outputs']} same as seed", s["differing"][:4])
