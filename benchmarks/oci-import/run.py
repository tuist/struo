#!/usr/bin/env python3
"""Paired local OCI import diagnostic using a deterministic, offline image."""

import argparse
import gzip
import hashlib
import io
import json
import math
import os
import platform
import shutil
import statistics
import subprocess
import tarfile
import tempfile
import time
from pathlib import Path


def sha(data):
    return hashlib.sha256(data).hexdigest()


def file_sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def write_tar(stream, entries):
    with tarfile.open(fileobj=stream, mode="w") as archive:
        for name, data in sorted(entries.items()):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))


def image(path, layer, diff_id, revision, stale=False):
    files = {"oci-layout": encode({"imageLayoutVersion": "1.0.0"})}

    def put(data, media_type):
        digest = sha(data)
        files[f"blobs/sha256/{digest}"] = data
        return {"digest": f"sha256:{digest}", "mediaType": media_type, "size": len(data)}

    config = put(encode({"architecture": "amd64", "os": "linux",
                         "config": {"Env": [f"REVISION={revision}"]},
                         "rootfs": {"type": "layers", "diff_ids": [f"sha256:{diff_id}"]}}),
                 "application/vnd.oci.image.config.v1+json")
    descriptor = put(encode({"schemaVersion": 2, "config": config,
                             "layers": [put(layer, "application/vnd.oci.image.layer.v1.tar+gzip")]}),
                     "application/vnd.oci.image.manifest.v1+json")
    files["index.json"] = encode({"schemaVersion": 2, "manifests": [descriptor]})
    if stale:
        files["stale"] = b"removed after seed"
    with path.open("wb") as stream:
        write_tar(stream, files)
    return {name: sha(data) for name, data in files.items()}


def validate(workspace, expected):
    archive, = (workspace / ".struo/out").rglob("image.oci.tar")
    layout = archive.with_name("layout")
    actual = {str(path.relative_to(layout)): file_sha(path)
              for path in layout.rglob("*") if path.is_file()}
    assert actual == expected, (actual.keys(), expected.keys())
    with tarfile.open(archive) as result:
        actual = {entry.name: hashlib.file_digest(result.extractfile(entry), "sha256").hexdigest()
                  for entry in result if entry.isfile()}
    assert actual == expected, (actual.keys(), expected.keys())
    checksum = file_sha(archive)
    assert archive.with_suffix(".tar.sha256").read_text().strip() == checksum
    return checksum


def native_import(tar, workspace, evidence, label, *, success=True):
    start = time.perf_counter_ns()
    destination = workspace / ".struo/out/image"
    with tempfile.TemporaryDirectory(dir=workspace) as work:
        stage = Path(work) / "image"
        layout = stage / "layout"
        layout.mkdir(parents=True)
        extract = subprocess.run([str(tar), "-xf", str(workspace / "input.tar"), "-C", str(layout)],
                                 env={}, capture_output=True, check=False)
        if extract.returncode == 0:
            archive = stage / "image.oci.tar"
            entries = sorted(path.name for path in layout.iterdir())
            subprocess.run([str(tar), "--format=ustar", "--sort=name", "--mtime=@0", "--owner=0",
                            "--group=0", "--numeric-owner", "--mode=a=rX,u+w", "-cf", str(archive),
                            "-C", str(layout), "--", *entries], env={}, check=True)
            archive.with_suffix(".tar.sha256").write_text(file_sha(archive) + "\n")
            if destination.exists():
                shutil.rmtree(destination)
            destination.parent.mkdir(parents=True, exist_ok=True)
            stage.rename(destination)
    elapsed = time.perf_counter_ns() - start
    (evidence / f"{label}.stderr").write_bytes(extract.stderr)
    assert (extract.returncode == 0) == success, (label, extract.returncode)
    return elapsed, []


def build(binary, state, evidence, label, *, trace=False, success=True):
    workspace = state / "workspace"
    logs = state / "state"
    previous = set(logs.rglob("*.log"))
    env = {**os.environ, "HOME": str(state / "home"), "XDG_STATE_HOME": str(logs),
           "XDG_CONFIG_HOME": str(state / "config"), "XDG_CACHE_HOME": str(state / "cache"),
           "STRUO_CACHE_PROVIDER": "local", "STRUO_CHANGE_TRACKER": "0",
           "STRUO_LOG": "struo=debug,struo_cli=debug,struo_core=debug,struo_cas=debug,struo_frontend=debug,warn",
           "RUST_LOG": "error"}
    command = [str(binary), "--format", "json", "build", "image"]
    if trace:
        command = ["strace", "-f", "-s", "256", "-e", "trace=execve,mkdir,copy_file_range,sendfile",
                   "-o", str(evidence / f"{label}.strace"), *command]
    start = time.perf_counter_ns()
    result = subprocess.run(command, cwd=workspace, env=env, capture_output=True, check=False)
    wall_ns = time.perf_counter_ns() - start
    (evidence / f"{label}.stdout").write_bytes(result.stdout)
    (evidence / f"{label}.stderr").write_bytes(result.stderr)
    log, = set(logs.rglob("*.log")) - previous
    shutil.copyfile(log, evidence / f"{label}.log")
    if (result.returncode == 0) != success:
        raise RuntimeError(f"{label} returned {result.returncode}; see {evidence}")
    misses = []
    for line in log.read_text().splitlines():
        fields = json.loads(line)["fields"]
        if fields.get("message") == "completed cacheable declared graph action" and fields.get("cache") == "miss":
            misses.append(fields["identifier"])
    return wall_ns, sorted(misses)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path)
    parser.add_argument("--candidate-keeps-layout-copy", action="store_true")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--mib", type=int, default=16)
    parser.add_argument("--profile", action="store_true")
    parser.add_argument("--native", action="store_true", help="include GNU tar extraction/repack + SHA-256")
    args = parser.parse_args()
    if args.rounds < 1 or not 1 <= args.mib <= 64:
        parser.error("require at least one round and 1 to 64 MiB")
    out = args.out.resolve()
    out.mkdir()
    raw = out / "raw"
    raw.mkdir()
    modes = {"baseline": args.baseline.resolve()}
    if args.candidate:
        modes["candidate"] = args.candidate.resolve()
    tar = Path(shutil.which("tar")).resolve()
    meta = {"binary_sha256": {mode: file_sha(binary) for mode, binary in modes.items()},
            "candidate_keeps_layout_copy": args.candidate_keeps_layout_copy,
            "rounds": args.rounds, "layer_payload_mib": args.mib, "uname": platform.uname()._asdict(),
            "affinity_cpus": len(os.sched_getaffinity(0)),
            "tar": subprocess.check_output([str(tar), "--version"], text=True, env={}).splitlines()[0],
            "tar_sha256": file_sha(tar), "native": args.native,
            "python": platform.python_version()}
    (out / "meta.json").write_bytes(encode(meta) + b"\n")
    layer_tar = io.BytesIO()
    write_tar(layer_tar, {"payload.bin": hashlib.shake_256(b"struo-oci-import-v1").digest(args.mib << 20)})
    diff_id = sha(layer_tar.getbuffer())
    layer = gzip.compress(layer_tar.getbuffer(), compresslevel=1, mtime=0)
    layer_tar.close()
    if args.native:
        modes["native"] = None
    for mode in modes:
        state = out / mode
        (state / "home").mkdir(parents=True)
        workspace = state / "workspace"
        workspace.mkdir()
        (workspace / "struo.star").write_text(
            'oci_import(name = "image", archive = "input.tar")\n')
    measurements = []

    def trial(revision, scenario, *, timed=False):
        checksums = set()
        input_checksums = set()
        order = list(modes if (revision + (scenario == "noop")) % 2 else reversed(modes))
        if args.native and scenario in ("edit", "noop"):
            order.remove("native")
            order.insert((revision - 1 + (scenario == "noop")) % 3, "native")
        for mode in order:
            state = out / mode
            workspace = state / "workspace"
            source = workspace / "input.tar"
            expected = image(out / f"{mode}.next", layer, diff_id, revision, revision == 0)
            if scenario != "noop":
                (out / f"{mode}.next").replace(source)
            label = f"{revision:03d}-{scenario}-{mode}"
            if mode == "native":
                wall_ns, misses = native_import(tar, workspace, raw, label)
            else:
                wall_ns, misses = build(modes[mode], state, raw, label, trace=scenario == "trace")
            if scenario == "noop":
                assert not misses, (label, misses)
            elif mode != "native":
                expected_misses = ["image:oci-import", "image:oci-import-archive"]
                if mode == "baseline" or args.candidate_keeps_layout_copy:
                    expected_misses.append("image:oci-import-layout")
                assert misses == expected_misses, (label, misses)
            checksum = validate(workspace, expected)
            input_checksum = file_sha(source)
            if mode != "native":
                checksums.add(checksum)
            input_checksums.add(input_checksum)
            entry = {"round": revision, "scenario": scenario, "mode": mode, "wall_ns": wall_ns,
                     "input_sha256": input_checksum, "archive_sha256": checksum, "order": order,
                     "cache_misses": misses}
            if scenario == "noop" and mode == "native":
                entry["work"] = "uncached_repeat"
            with (out / "samples.jsonl").open("a") as samples:
                samples.write(json.dumps(entry) + "\n")
            if timed:
                measurements.append(entry)
        assert len(checksums) == 1, (scenario, revision, checksums)
        assert len(input_checksums) == 1, (scenario, revision, input_checksums)

    trial(0, "seed")
    if args.profile:
        trial(-1, "trace")
    for revision in range(1, args.rounds + 1):
        trial(revision, "edit", timed=True)
        trial(revision, "noop", timed=True)

    expected = image(out / "last.tar", layer, diff_id, args.rounds)
    for mode, binary in modes.items():
        state = out / mode
        workspace = state / "workspace"
        if mode != "native":
            shutil.rmtree(workspace / ".struo/out")
            _, misses = build(binary, state, raw, f"restore-{mode}")
            assert not misses, (mode, misses)
        previous = validate(workspace, expected)
        # Truncate within the first large blob, after earlier entries were extracted.
        with (workspace / "input.tar").open("r+b") as stream:
            stream.truncate(len(layer) // 2)
        if mode == "native":
            native_import(tar, workspace, raw, f"failed-{mode}", success=False)
        else:
            build(binary, state, raw, f"failed-{mode}", success=False)
        assert validate(workspace, expected) == previous

    summary = {}
    for scenario in ("edit", "noop"):
        summary[scenario] = {}
        for mode in modes:
            times = sorted(entry["wall_ns"] / 1e9 for entry in measurements
                           if (entry["scenario"], entry["mode"]) == (scenario, mode))
            summary[scenario][mode] = {"n": len(times), "median_s": statistics.median(times),
                                       "p95_s": times[math.ceil(len(times) * .95) - 1],
                                       "min_s": times[0], "max_s": times[-1]}
        if "candidate" in modes:
            trials = {(entry["round"], entry["mode"]): entry["wall_ns"] for entry in measurements
                      if entry["scenario"] == scenario}
            paired = [(trials[revision, "baseline"], trials[revision, "candidate"])
                      for revision in range(1, args.rounds + 1)]
            summary[scenario]["paired"] = {"candidate_slower": sum(a > b for b, a in paired),
                                           "median_candidate_over_baseline": statistics.median(a / b for b, a in paired)}
    result = json.dumps(summary, indent=2) + "\n"
    (out / "summary.json").write_text(result)
    print(result, end="")


if __name__ == "__main__":
    main()
