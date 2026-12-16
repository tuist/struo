from pathlib import Path
import collections
import datetime
import json
import statistics
import tarfile


run = Path(__file__).resolve().parent
samples = []
with tarfile.open(run / "raw.tar.gz") as archive:
    for member in archive:
        if not member.name.endswith(".log") or "-leaf-" not in member.name:
            continue
        events = [json.loads(line) for line in archive.extractfile(member).read().decode().splitlines()]
        events.sort(key=lambda event: event["timestamp"])
        round_number, variant, scenario = member.name.split("/")[1].split("-", 2)
        variant, scenario = variant + "-" + scenario.split("-", 1)[0], scenario.split("-", 1)[1]

        def seconds(event):
            return datetime.datetime.fromisoformat(event["timestamp"]).timestamp()

        root_done = next(event for event in events if
                         event["fields"]["message"] == "completed cacheable declared graph action"
                         and event["fields"].get("identifier") == "cargo_helix_term_bin_hx:rustc")
        hits = [event for event in events if event["fields"]["message"] == "reused remembered deferred graph"]
        messages = collections.Counter(event["fields"]["message"] for event in events)
        samples.append({
            "round": int(round_number),
            "variant": variant,
            "scenario": scenario,
            "log": member.name,
            "cached_expansions": len(hits),
            "target_records_across_expansions": sum(event["fields"]["targets"] for event in hits),
            "cached_expansions_after_app_action": sum(seconds(event) > seconds(root_done) for event in hits),
            "last_expansion_after_app_action_seconds": seconds(hits[-1]) - seconds(root_done),
            "session_after_app_action_seconds": seconds(events[-1]) - seconds(root_done),
            "graph_reload_messages": messages["workspace manifests moved; deriving the graph again"],
            "settled_graph_failures": [event["fields"].get("reason") for event in events if
                                       event["fields"]["message"] == "settled graph is not reusable; resolving the graph again"],
        })

summary = []
for variant in sorted({sample["variant"] for sample in samples}):
    for scenario in sorted({sample["scenario"] for sample in samples}):
        selected = [sample for sample in samples if sample["variant"] == variant and sample["scenario"] == scenario]
        fields = ("cached_expansions", "target_records_across_expansions", "cached_expansions_after_app_action",
                  "last_expansion_after_app_action_seconds", "session_after_app_action_seconds")
        summary.append({"variant": variant, "scenario": scenario, "n": len(selected), **{
            field: {"median": statistics.median(sample[field] for sample in selected),
                    "min": min(sample[field] for sample in selected),
                    "max": max(sample[field] for sample in selected)} for field in fields
        }})

assert len(samples) == 24
assert all(sample["cached_expansions"] == 149 and sample["graph_reload_messages"] == 2 for sample in samples)
(run / "graph-replay-attribution.json").write_text(json.dumps({"samples": samples, "summary": summary}, indent=2) + "\n")
for row in summary:
    print(row["variant"], row["scenario"], "records", row["target_records_across_expansions"]["median"],
          "after-app seconds", round(row["session_after_app_action_seconds"]["median"], 3))
