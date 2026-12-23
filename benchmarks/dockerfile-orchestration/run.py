#!/usr/bin/env python3
"""Run against an already configured, dedicated remote Buildx builder."""

import argparse
import hashlib
import io
import json
import math
import os
import shutil
import statistics
import subprocess
import tarfile
import time
from pathlib import Path


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_layout(layout, archive, expected, labels):
    def check_index(read):
        index = json.loads(read("index.json"))

        def blob(desc):
            data = read("blobs/sha256/" + desc["digest"].removeprefix("sha256:"))
            assert hashlib.sha256(data).hexdigest() == desc["digest"][7:] and len(data) == desc["size"]
            return data

        descriptor, = index["manifests"]
        manifest = json.loads(blob(descriptor))
        assert json.loads(blob(manifest["config"]))["config"].get("Labels", {}) == labels
        layer, = manifest["layers"]
        with tarfile.open(fileobj=io.BytesIO(blob(layer))) as contents:
            assert contents.extractfile("payload.txt").read() == expected
        return descriptor["digest"]

    manifest = check_index(lambda path: (layout / path).read_bytes())
    with tarfile.open(archive) as tar:
        assert check_index(lambda path: tar.extractfile(path).read()) == manifest
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path, help="candidate binary, or '-' for a baseline/native pair")
    parser.add_argument("builder")
    parser.add_argument("out", type=Path)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--instructions", action="store_true")
    parser.add_argument("--edit-recipe", action="store_true", help="also change a Dockerfile comment on edit rounds")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("rounds must be positive")
    out = args.out.resolve()
    out.mkdir()
    docker = Path(shutil.which("docker")).resolve()
    binaries = {"baseline": args.baseline.resolve()}
    if args.candidate != Path("-"):
        binaries["candidate"] = args.candidate.resolve()
    modes = [*binaries, "buildx"]
    labels = {f"org.example.benchmark.key{index}": f"value{index}" for index in range(500)}
    label_args = [f"{key}={value}" for key, value in labels.items()]
    recipe = "FROM scratch\nCOPY payload.txt /payload.txt\n" + (
        "LABEL " + " ".join(label_args) + "\n" if args.instructions else "".join(f"LABEL {arg}\n" for arg in label_args)
    )
    (out / "Dockerfile").write_text(recipe)
    meta = {"binary_sha256": {key: sha(path) for key, path in binaries.items()}, "docker_sha256": sha(docker),
            "rounds": args.rounds, "dockerfile_sha256": sha(out / "Dockerfile"), "instructions": args.instructions,
            "edit_recipe": args.edit_recipe,
            "buildx": subprocess.check_output([docker, "buildx", "version"], text=True).strip(),
            "builder": subprocess.check_output([docker, "buildx", "inspect", args.builder, "--bootstrap"], text=True)}
    (out / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
    for mode in modes:
        workspace = out / mode / "workspace"
        workspace.mkdir(parents=True)
        (workspace / "Dockerfile").write_text(recipe)
        if mode != "buildx":
            (workspace / "struo.star").write_text(
                'dockerfile_image(\n    name = "image",\n'
                f'    execution_mode = {json.dumps("auto" if args.instructions else "buildkit")},\n'
                '    format = "oci",\n    platform = "linux/amd64",\n'
                f'    builder = {json.dumps(args.builder)},\n    cacheable = True,\n    pull = False,\n)\n'
            )
    raw = out / "raw"
    raw.mkdir()
    rows = []

    def trial(mode, revision, scenario, phase):
        state = out / mode
        workspace = state / "workspace"
        env = {**os.environ, "XDG_CACHE_HOME": str(state / "cache"),
               "XDG_STATE_HOME": str(state / "state"), "XDG_CONFIG_HOME": str(state / "config"),
               "STRUO_CHANGE_TRACKER": "0", "STRUO_CACHE_PROVIDER": "local", "OTEL_TRACES_EXPORTER": "none",
               "STRUO_LOG": "struo_cli=debug,struo_frontend=debug,struo_core=debug,warn"}
        expected = f"pinned image payload {phase} {revision:04}\n".encode()
        if scenario != "noop":
            (workspace / "payload.txt").write_bytes(expected)
            if args.edit_recipe:
                (workspace / "Dockerfile").write_text(recipe + f"# benchmark edit {phase} {revision:04}\n")
        name = f"{phase}-{revision:03}-{scenario}-{mode}"
        logs = state / "state"
        previous = set(logs.rglob("*.log"))
        if mode in binaries:
            product = workspace / ".struo/out/image"
            command = [binaries[mode], "--format", "json", "build", "image"]
        else:
            product = state / "output"
            product.mkdir(exist_ok=True)
            command = [docker, "buildx", "build", "--builder", args.builder, "--platform", "linux/amd64",
                       "--progress", "plain", "--provenance=false", "--sbom=false", "--network", "default",
                       "--file", "Dockerfile", "--metadata-file", str(product / "build-metadata.json"),
                       "--build-arg", "SOURCE_DATE_EPOCH=0", "--tag", "struo-image:latest",
                       "--output", f"type=oci,dest={product / 'image.oci.tar'},rewrite-timestamp=true",
                       "--output", f"type=oci,tar=false,dest={product / 'layout'},rewrite-timestamp=true", "."]
        if phase == "trace":
            command = ["strace", "-f", "-s", "256", "-e", "trace=execve,openat", "-o", raw / f"{name}.strace", *command]
        start = time.perf_counter_ns()
        result = subprocess.run(command, cwd=workspace, env=env, capture_output=True, check=False)
        elapsed = time.perf_counter_ns() - start
        (raw / f"{name}.stdout").write_bytes(result.stdout)
        (raw / f"{name}.stderr").write_bytes(result.stderr)
        result.check_returncode()
        if mode in binaries:
            log, = set(logs.rglob("*.log")) - previous
            shutil.copyfile(log, raw / f"{name}.log")
            assert json.loads(result.stdout)["cache"] == ("hit" if scenario == "noop" else "miss")
        layout = product / ("export/layout" if args.instructions and mode in binaries else "layout")
        digest = check_layout(layout, product / "image.oci.tar", expected, labels)
        return {"round": revision, "scenario": scenario, "mode": mode, "wall_ns": elapsed, "manifest": digest,
                "input_sha256": hashlib.sha256(expected).hexdigest()}

    for phase, rounds in [("seed", [0]), ("trace", [0]), ("timed", range(1, args.rounds + 1))]:
        for revision in rounds:
            for scenario in (["edit", "noop"] if phase == "timed" else ["edit"]):
                offset = (revision + (scenario == "noop")) % len(modes)
                order = modes[offset:] + modes[:offset]
                if len(modes) == 3 and revision % 2 == 0:
                    order.reverse()
                comparison = [trial(mode, revision, scenario, phase) for mode in order]
                same_exporter = [row for row in comparison if row["mode"] in binaries or not args.instructions]
                assert len({row["manifest"] for row in same_exporter}) == 1, comparison
                rows.extend({**row, "phase": phase, "order": order} for row in comparison)
                (out / "samples.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
    summary = {}
    for scenario in ("edit", "noop"):
        by_mode = {}
        for mode in modes:
            measured = [row["wall_ns"] / 1e9 for row in rows if row["phase"] == "timed"
                        and (row["scenario"], row["mode"]) == (scenario, mode)]
            by_mode[mode] = measured
        summary[scenario] = {mode: {"n": len(times), "median_s": statistics.median(times),
                                    "p95_s": sorted(times)[math.ceil(len(times) * .95) - 1]}
                             for mode, times in by_mode.items()}
        compared = "candidate" if "candidate" in binaries else "baseline"
        summary[scenario][f"{compared}_slower_count"] = {
            mode: sum(after > before for after, before in zip(by_mode[compared], by_mode[mode]))
            for mode in modes if mode != compared
        }
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
