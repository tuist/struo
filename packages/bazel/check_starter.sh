#!/usr/bin/env bash
set -euo pipefail

struo=${1:?pass the path to the built Struo executable}
starter=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../crates/struo-frontend/prelude/examples/bazel-workspace-native-project" && pwd)
: "${STRUO_BAZEL_INSTALL_BASE:?configure the pinned Bazel installation}"
: "${STRUO_BAZEL_BRIDGE_CLASSPATH:?configure the compiled Bazel bridge}"
: "${STRUO_BAZEL_DRIVER:?configure the Bazel bridge driver}"
: "${STRUO_BAZEL_PYTHON:?configure a Python interpreter}"
workspace=$(mktemp -d)
workspace=$(cd "$workspace" && pwd -P)
trap 'rm -rf "$workspace"' EXIT
export STRUO_CACHE_PROVIDER=local
python_lib=${2:-}
if [[ -n "$python_lib" ]]; then
  if env -i "$STRUO_BAZEL_PYTHON" --version > "$workspace/loader.log" 2>&1; then
    echo 'Expected the CI Python to require its declared library directory' >&2
    exit 1
  fi
  grep -F 'libpython' "$workspace/loader.log"
  env -i LD_LIBRARY_PATH="$python_lib" "$STRUO_BAZEL_PYTHON" --version
  {
    cat <<'PY'
import json, os, sys

if "STRUO_BAZEL_STARTER_PARENT" in os.environ:
    raise RuntimeError("native launcher inherited an unrelated parent variable")
with open(sys.argv[1]) as request:
    if "LD_LIBRARY_PATH" in json.load(request)["client_env"]:
        raise RuntimeError("launcher configuration leaked into Bazel client_env")
PY
    cat "$STRUO_BAZEL_DRIVER"
  } > "$workspace/probe_driver.py"
  export STRUO_BAZEL_DRIVER="$workspace/probe_driver.py"
  export STRUO_BAZEL_STARTER_PARENT=must_not_leak
fi

for kind in bazel_workspace bazel_resolved_graph bazel_target bazel_binary bazel_test; do
  root="$workspace/$kind"
  cp -R "$starter" "$root"
  "$struo" -C "$root" --format json query validate-workspace | jq -e .valid
  "$struo" -C "$root" --format json query targets | jq -e 'any(.[]; .id == "bazel")'
  if [[ "$kind" != bazel_workspace ]]; then
    printf '{"lockFileVersion":28,"registryFileHashes":{}}\n' > "$workspace/expected.lock"
    cp "$workspace/expected.lock" "$root/MODULE.bazel.lock"
  fi
  if [[ -n "$python_lib" ]]; then
    if [[ "$kind" == bazel_workspace ]]; then
      if LD_LIBRARY_PATH="$python_lib" "$struo" -C "$root" --format json build bazel > "$workspace/undeclared.log" 2>&1; then
        echo 'Native launcher unexpectedly used the ambient library directory' >&2
        exit 1
      fi
      if ! grep -F 'bazel_query_0:native' "$workspace/undeclared.log" | grep -F 'exit code 127'; then
        cat "$workspace/undeclared.log" >&2
        exit 1
      fi
    fi
    LIBRARY_PATH=$(jq -n --arg path "$python_lib" '$path') perl -pi -e \
      's/name = "bazel",/name = "bazel", native_tool_env = {"LD_LIBRARY_PATH": $ENV{LIBRARY_PATH}},/' "$root/struo.star"
    grep -qF native_tool_env "$root/struo.star"
  fi
  if [[ -n "$python_lib" && "$kind" == bazel_workspace ]]; then
    LD_LIBRARY_PATH="$workspace/nonexistent" "$struo" -C "$root" --format json build bazel --graph-inventory > "$workspace/build.json"
  else
    env -u LD_LIBRARY_PATH "$struo" -C "$root" --format json build bazel --graph-inventory > "$workspace/build.json"
  fi

  jq -e '.lockFileVersion == 28' "$root/.struo/out/bazel_selected/MODULE.bazel.lock"
  jq -e '.updates | any(.destination == "MODULE.bazel.lock")' "$root/.struo/out/bazel_selected/source_transaction.json"
  if [[ "$kind" == bazel_workspace ]]; then
    test ! -e "$root/MODULE.bazel.lock"
  else
    cmp "$workspace/expected.lock" "$root/MODULE.bazel.lock"
  fi

  jq -e '
    .graph_inventory | select(.complete == true) | .targets |
    map({key: .id, value: .kind}) | from_entries |
    .bazel == "bazel_workspace" and
    .bazel_ready == "bazel_resolved_graph" and
    .bz_hello == "bazel_target" and
    .bz_hello_binary == "bazel_binary" and
    .bz_hello_test == "bazel_test"
  ' "$workspace/build.json"

  for entry in 'bz_hello hello.txt' 'bz_hello_binary hello_binary.ok' 'bz_hello_test hello_test.ok'; do
    read -r target output <<< "$entry"
    path=$(find "$root/.struo/out/$target/execroot/bazel-out" -type f -name "$output")
    if [[ "$output" == *.ok ]]; then
      test -x "$path"
      printf '#!/bin/sh\n# hello from %s\n' "$target" | cmp - "$path"
      test -L "$path.runfiles/_main/$output"
      test -L "$path.runfiles/_repo_mapping"
      cmp "$path" "$path.runfiles/_main/$output"
      cmp "$path.repo_mapping" "$path.runfiles/_repo_mapping"
      grep -Fqx "_main/$output $path" "$path.runfiles/MANIFEST"
      runfile=$(find "$path.runfiles" -type l -name runfile.txt)
      test -L "$runfile"
      printf 'hello from the local Bazel repository\n' | cmp - "$runfile"
      runfile_name=${runfile#"$path.runfiles/"}
      grep -Fqx "$runfile_name $root/.struo/out/$target/execroot/external/bazel_tools/tools/test/runfile.txt" "$path.runfiles/MANIFEST"
    else
      printf 'hello from %s\n' "$target" | cmp - "$path"
    fi
  done
done
