#!/usr/bin/env bash
# Runs a public repository's workflows for one event:
#   run.sh <owner/name> <plan|run> <event> [workflow.yml ...]
# <event> is vcs.ref_changed, vcs.change_proposed, schedule or manual.
set -euo pipefail

repository=$1 mode=$2 kind=$3
shift 3
here=$(cd "$(dirname "$0")" && pwd)
root=${PIPELINES_ROOT:-$HOME/pipelines}
checkout=$root/checkouts/${repository//\//__}
struo=${STRUO:-$HOME/struo-dev}

if [ ! -d "$checkout" ]; then
  mkdir -p "$root/checkouts"
  # Two commits, so the event has a base and a list of changed paths, and only
  # the files the graph reads. Jobs check out the rest on their own machine.
  GIT_TERMINAL_PROMPT=0 git -c credential.helper= clone -q --depth 2 --filter=blob:none --no-checkout "https://github.com/$repository" "$checkout"
  git -C "$checkout" sparse-checkout set --no-cone /.github/ action.yml action.yaml
  GIT_TERMINAL_PROMPT=0 git -C "$checkout" -c credential.helper= checkout -q
fi
# Tools here may be version-manager shims that read the checkout's own
# configuration, so nothing but git looks inside it.
in_checkout() { git -C "$checkout" "$@"; }
branch=$(in_checkout branch --show-current)
revision=$(in_checkout rev-parse HEAD)
base=$(in_checkout rev-parse -q --verify HEAD^ || true)

# The graph's workspace holds only workflows and action metadata. Loading the
# checkout itself would let native project discovery run its build tools here,
# outside a job's machine.
workspace=$root/workspaces/${repository//\//__}
rm -rf "$workspace"
mkdir -p "$workspace/.struo-pipelines"
in_checkout ls-files .github '*action.yml' '*action.yaml' | tar -C "$checkout" -c --no-recursion -T - | tar -x -C "$workspace"
paths=$(if [ -n "${ALL_PATHS:-}" ] || [ -z "$base" ]; then echo null; else in_checkout diff --name-only "$base" "$revision" | jq -R . | jq -s .; fi)
cd "$workspace"
cp "$here/runner.mjs" .struo-pipelines/
# A project module is one file; built-in modules could stay apart.
cat "$here/expressions.star" "$here/github_actions.star" > .struo-pipelines/github_actions.star
cat > struo.toml <<'TOML'
[modules]
paths = [".struo-pipelines/*.star"]

[[target]]
name = "pipelines"
kind = "github_workflows"
[target.attrs]
event = ".struo-pipelines/event.json"
resolver_inputs = [".github/workflows/*.yml", ".github/workflows/*.yaml", ".struo-pipelines/event.json"]
TOML

jq -n --arg event "$kind" --arg ref "refs/heads/$branch" --arg revision "$revision" --arg base "$base" \
  --arg owner "${repository%/*}" --arg name "${repository#*/}" --arg branch "$branch" --arg run "$(date +%s%N | cut -c6-15)" \
  --argjson paths "$paths" --arg machines "${MACHINES:-}" \
  --argjson only "$(printf '%s\n' "$@" | jq -R 'select(length > 0)' | jq -s .)" \
  '{event: $event, partial: (env.PARTIAL == "1"), ref: $ref, revision: $revision, run_id: $run, changed_paths: $paths, only: $only, machines: ($machines | split(" ")),
    repository: {owner: $owner, name: $name, default_branch: $branch}}
   + (if $base == "" then {} else {base: $base} end)
   + (if $event == "vcs.change_proposed" then {change: {number: 1, head_ref: "change", action: "synchronize"}} else {} end)' \
  > .struo-pipelines/event.json

# KEEP limits a workflow to some of its jobs, for machines that cannot hold all.
[ -z "${KEEP:-}" ] || for file in "$@"; do python3 -I "$here/ci/keep.py" ".github/workflows/$file" $KEEP; done
target=$([ "$mode" = plan ] && echo plan || echo pipelines)
# Nothing of this machine's environment reaches Struo or the steps.
exec env -i HOME="$root/home" PATH="${PIPELINES_PATH:-/usr/local/bin:/usr/bin:/bin}" STRUO_CACHE_PROVIDER=local \
  "$struo" build "$target"
