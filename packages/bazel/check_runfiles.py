"""CLI regression for a spawn consuming graph-owned Bazel runfiles."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


STRUO = Path(sys.argv[1]).resolve(strict=True)
TREE = "bazel-out/app.runfiles"
ENTRY = "_main/files/data"
OUTPUT = "bazel-out/observed"


def write_graph(root, identity, mapping, descendant=False):
    paths = [TREE + "_manifest", TREE + "/MANIFEST", TREE, OUTPUT, "first", "second"]
    inputs = [2, 5, 6]
    if descendant:
        paths.append(TREE + "/_main/files")
    manifest = "" if mapping is None else f"{ENTRY} {mapping}\n"
    graph = {
        "pathFragments": [{"id": i, "label": path} for i, path in enumerate(paths, 1)],
        "artifacts": [{"id": i, "pathFragmentId": i} for i in range(1, len(paths) + 1)],
        "depSetOfFiles": [
            {"id": 1, "directArtifactIds": [1]},
            {"id": 2, "directArtifactIds": inputs},
            {"id": 3, "directArtifactIds": [7 if descendant else 3]},
        ],
        "actions": [
            {"mnemonic": "SourceSymlinkManifest", "outputIds": [1], "fileContents": manifest},
            {"mnemonic": "SymlinkTree", "outputIds": [2], "inputDepSetIds": [1]},
            {"mnemonic": "RunfilesTree", "outputIds": [3], "inputDepSetIds": [2]},
            {"mnemonic": "Spawn", "outputIds": [4], "inputDepSetIds": [3], "arguments": [
                "/bin/sh", "-ec", f"{{ if [ -e {TREE}/{ENTRY} ]; then /bin/cat {TREE}/{ENTRY}; "
                f"else printf 'absent\\n'; fi; /bin/cat {TREE}/MANIFEST; }} > {OUTPUT}",
            ]},
        ],
    }
    (root / "struo.star").write_text(f'''bazel_target(
    name = "consumer",
    srcs = ["first", "second"],
    _bazel_resolved = True,
    bazel_label = "//:consumer",
    bazel_rule_kind = "genrule",
    toolchain_inputs = [{json.dumps(str(identity))}],
    _graph_actions = {json.dumps(json.dumps(graph))},
    _graph_outputs = ["{OUTPUT}"],
    _graph_repositories = {{}},
    _graph_analysis_paths = {{
        "execution_root": "/native/execroot/_main",
        "output_base": "/native",
        "workspace": "/staged",
    }},
)
''')


def build(root, env, status, content, mapping):
    def invoke(*args):
        return subprocess.run([STRUO, "-C", root, "--format", "json", *args], env=env,
                              stdout=subprocess.PIPE, check=True).stdout

    shadow = root / ".struo/out/consumer/execroot"
    output = shadow / OUTPUT
    output.unlink(missing_ok=True)
    invoke("build", "consumer")
    evidence = json.loads(invoke("query", "evidence"))
    action = max((record for record in evidence if record.get("kind") == "action_result"
                  and list(record.get("outputs", {})) == [str(output.relative_to(root))]),
                 key=lambda record: record["created_at_unix_ms"])
    assert action["cache"] == status, (root, status, action["cache"])
    line = f"{ENTRY} {shadow / mapping if mapping else ''}\n" if mapping is not None else "\n"
    assert output.read_text() == content + line, output.read_text()
    entry = shadow / TREE / ENTRY
    assert entry.is_symlink() == bool(mapping), entry
    if mapping == "":
        assert entry.is_file() and entry.read_bytes() == b"", entry
    if mapping is None:
        assert not entry.exists(), entry
    return action["action_digest"]


with tempfile.TemporaryDirectory(prefix="struo-bazel-runfiles-") as temporary:
    base = Path(temporary).resolve()
    env = dict(os.environ, STRUO_CACHE_PROVIDER="local", XDG_CACHE_HOME=str(base / "cache"))
    identity = base / "toolchain"
    identity.write_text("runfiles consumer\n")
    one, two = base / "one", base / "two"
    for checkout in (one, two):
        checkout.mkdir()
        (checkout / "first").write_text("initial\n")
        (checkout / "second").write_text("alternate\n")
        write_graph(checkout, identity, "first")
    first = build(one, env, "miss", "initial\n", "first")
    assert build(one, env, "hit", "initial\n", "first") == first
    assert build(two, env, "miss", "initial\n", "first") != first
    (one / "first").write_text("edited\n")
    assert build(one, env, "miss", "edited\n", "first") != first
    write_graph(one, identity, "second")
    build(one, env, "miss", "alternate\n", "second")
    write_graph(one, identity, "second", descendant=True)
    descendant = build(one, env, "miss", "alternate\n", "second")
    assert build(one, env, "hit", "alternate\n", "second") == descendant
    (one / "second").write_text("edited through descendant\n")
    assert build(one, env, "miss", "edited through descendant\n", "second") != descendant
    write_graph(one, identity, "")
    build(one, env, "miss", "", "")
    write_graph(one, identity, None)
    build(one, env, "miss", "absent\n", None)
    (one / "first").write_text("initial\n")
    write_graph(one, identity, "first")
    assert build(one, env, "hit", "initial\n", "first") == first

print("Bazel runfiles consumer cache regression passed")
