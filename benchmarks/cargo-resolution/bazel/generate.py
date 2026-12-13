#!/usr/bin/env python3
"""Write rules_rust BUILD files for every workspace library and binary.

External crates come from crate_universe (`crate.from_cargo`) with the
checkout's Cargo.lock. Workspace crates get rust_library, rust_proc_macro,
rust_static_library, rust_shared_library, and rust_binary targets with the
features and normal dependencies `cargo build --workspace` selects, read from
`cargo tree --workspace -e normal --depth 1 --no-dedupe --prefix depth
-f '{p}|{f}'`. `cargo metadata` alone would fold in features that only
dev-dependencies enable. Tests, examples, and benches are left out for every
tool.

usage: generate.py CHECKOUT METADATA_JSON TREE_TXT MODULE_NAME [RUSTC_FLAG ...]
"""
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
root = Path(sys.argv[1]).resolve()
meta = json.loads(Path(sys.argv[2]).read_text())
tree_lines = Path(sys.argv[3]).read_text().splitlines()
module_name = sys.argv[4]
rustc_flags = sys.argv[5:]
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
members = set(meta["workspace_members"])
ws_root = Path(meta["workspace_root"])
LIB_KINDS = ("lib", "rlib", "proc-macro", "staticlib", "cdylib")

by_identity = {
    (p["name"], p["version"], p["id"] in members): p["id"] for p in meta["packages"]
}
selected_features, selected_deps, current = {}, {}, None
for line in tree_lines:
    match = re.match(r"^(\d+)(\S+) v(\S+)([^|]*)\|([^ ]*)", line)
    if not match:
        continue
    depth, name, version, suffix, features = match.groups()
    pid = by_identity[(name, version, f"({ws_root}" in suffix)]
    if depth == "0":
        current = pid
        selected_features[pid] = [f for f in features.split(",") if f]
        selected_deps.setdefault(pid, set())
    elif depth == "1":
        selected_deps[current].add(pid)


def rel(pkg):
    return Path(pkg["manifest_path"]).parent.relative_to(ws_root).as_posix()


def lib_target(pkg):
    return next((t for t in pkg["targets"] if set(t["kind"]) & set(LIB_KINDS)), None)


def crate_name(target):
    return target["name"].replace("-", "_")


def lib_label(pid):
    pkg = packages[pid]
    if pid in members:
        directory = rel(pkg)
        return f"//{'' if directory == '.' else directory}:{crate_name(lib_target(pkg))}"
    return f"@crates//:{pkg['name']}-{pkg['version']}"


def is_proc_macro(pid):
    return "proc-macro" in lib_target(packages[pid])["kind"]


def q(items):
    return "[" + ", ".join(json.dumps(i) for i in sorted(set(items))) + "]"


def crate_attrs(pid, extra_deps=()):
    deps, macros, aliases = list(extra_deps), [], {}
    for dep in nodes[pid]["deps"]:
        if dep["pkg"] not in selected_deps[pid] or not any(k["kind"] is None for k in dep["dep_kinds"]):
            continue
        label = lib_label(dep["pkg"])
        (macros if is_proc_macro(dep["pkg"]) else deps).append(label)
        if dep["name"] != crate_name(lib_target(packages[dep["pkg"]])):
            aliases[label] = dep["name"]
    pkg = packages[pid]
    lines = [
        f'    edition = "{pkg["edition"]}",',
        f'    version = "{pkg["version"]}",',
        f"    crate_features = {q(selected_features[pid])},",
        f"    deps = {q(deps)},",
        f"    proc_macro_deps = {q(macros)},",
        '    compile_data = glob(["**"], exclude = ["**/*.rs", "BUILD.bazel", "target/**"]),',
        '    visibility = ["//visibility:public"],',
    ]
    if aliases:
        lines.insert(4, f"    aliases = {json.dumps(aliases, sort_keys=True)},")
    return lines


def rule(kind, name, crate, root_path, attrs):
    return [
        f"{kind}(",
        f'    name = "{name}",',
        f'    crate_name = "{crate}",',
        f'    crate_root = "{root_path}",',
        '    srcs = glob(["**/*.rs"], exclude = ["target/**", "tests/**", "examples/**", "benches/**"]),',
        *attrs,
        ")",
        "",
    ]


builds = {}
for pid in sorted(members):
    pkg = packages[pid]
    base = Path(pkg["manifest_path"]).parent
    body = []
    lib = lib_target(pkg)
    if lib:
        name = crate_name(lib)
        src = Path(lib["src_path"]).relative_to(base).as_posix()
        kinds = lib["crate_types"]
        if "proc-macro" in kinds:
            body += rule("rust_proc_macro", name, name, src, crate_attrs(pid))
        else:
            body += rule("rust_library", name, name, src, crate_attrs(pid))
        if "staticlib" in kinds:
            body += rule("rust_static_library", f"{name}_staticlib", name, src, crate_attrs(pid))
        if "cdylib" in kinds:
            body += rule("rust_shared_library", f"{name}_cdylib", name, src, crate_attrs(pid))
    for target in (t for t in pkg["targets"] if t["kind"] == ["bin"]):
        extra = [f":{crate_name(lib)}"] if lib else []
        src = Path(target["src_path"]).relative_to(base).as_posix()
        body += rule("rust_binary", target["name"], crate_name(target), src, crate_attrs(pid, extra))
    header = []
    if body:
        header.append(
            'load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_library", '
            '"rust_proc_macro", "rust_shared_library", "rust_static_library")'
        )
    builds[rel(pkg)] = header + ['exports_files(["Cargo.toml"])', ""] + body

root_build = builds.setdefault(".", ['exports_files(["Cargo.toml"])', ""])
root_build[root_build.index('exports_files(["Cargo.toml"])')] = 'exports_files(["Cargo.toml", "Cargo.lock"])'
for directory, body in builds.items():
    (root / directory / "BUILD.bazel").write_text("\n".join(body))

manifests = sorted(
    ("//:Cargo.toml" if d == "." else f"//{d}:Cargo.toml") for d in [rel(packages[p]) for p in members]
)
if "//:Cargo.toml" not in manifests:
    manifests.insert(0, "//:Cargo.toml")
(root / "MODULE.bazel").write_text(
    (HERE / "MODULE.bazel.in")
    .read_text()
    .replace("@NAME@", module_name)
    .replace("@MANIFESTS@", ",\n        ".join(json.dumps(m) for m in manifests))
)
(root / ".bazelrc").write_text(
    "".join(f"build --@rules_rust//rust/settings:extra_rustc_flag={flag}\n" for flag in rustc_flags)
)
(root / ".bazelversion").write_text((HERE / "bazelversion").read_text())
print(f"{len(members)} workspace packages, {len(packages) - len(members)} external packages")
