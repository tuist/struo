#!/usr/bin/env python3
# Regenerates the RESULTS.md table: python3 summarize.py samples.json
# Round 1 repeats the smoke run's edits, so Struo could reuse them; it is left out.
import json, statistics as st, sys

samples = json.load(open(sys.argv[1]))
for scenario in ("core-edit", "leaf-edit"):
    seconds = {}
    for s in samples:
        if s["scenario"] == scenario and s["round"] >= 2:
            seconds.setdefault(s["tool"], {})[s["round"]] = s["seconds"]
    rounds = sorted(seconds["cargo"])
    for tool in ("cargo", "base", "patched"):
        values = [seconds[tool][r] for r in rounds]
        line = f"{scenario} {tool}: n={len(values)} median={st.median(values):.3f}s range={min(values):.3f}-{max(values):.3f}s"
        if tool != "cargo":
            ratios = [seconds[tool][r] / seconds["cargo"][r] for r in rounds]
            line += f" median paired ratio to Cargo={st.median(ratios):.3f} ({min(ratios):.3f}-{max(ratios):.3f})"
        print(line)
    ratios = [seconds["patched"][r] / seconds["base"][r] for r in rounds]
    print(f"{scenario} patched/base: median paired ratio={st.median(ratios):.3f}")
