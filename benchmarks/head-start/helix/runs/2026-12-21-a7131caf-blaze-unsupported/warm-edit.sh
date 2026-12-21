#!/usr/bin/env bash
# Paired local-state experiment, not a parity or correctness certification.
# Usage: STRUO_BINARY=/absolute/struo bash warm-edit.sh PROJECT PREPARED_CHECKOUT NEW_RESULTS
# PREPARED_CHECKOUT is read only: HEAD must be project.sh's pinned revision,
# setup() must already have been applied, and setup changes must be tracked.
# The driver creates and owns a disposable copy. It never builds in the input.
# Optional project.sh functions (all run in the disposable working directory):
# warm_edit_apply ROUND; warm_edit_revert ROUND; warm_edit_assert TOOL changed|restored
# warm_edit_drop_state TOOL: remove compiler state ONLY, preserving outputs/receipts.
# The latter enables output-only-local-first-edit, NOT a shared-cache restore.
# warm_edit_mutate FILE ROUND: make the round's edit to FILE instead of appending a
# comment, such as a semantic change inside a function body.
# Another build tool joins as the `competitor` variant when project.sh defines
# competitor_name, competitor_version (a command printing its version),
# competitor_build (a function run in the working directory) and, optionally,
# competitor_state: absolute directories outside the checkout that hold its caches.
# The driver snapshots, restores and EMPTIES them, so name dedicated directories.
# An optional competitor_stop function stops its daemons before each restore and
# fails if one survives;
# an optional competitor_reset function returns that state to the tool's cold
# baseline before its seed build, so state left by an earlier run cannot leak in.
# An optional competitor_settle function waits, untimed, for work the tool keeps
# doing on its state after a build returns: before each snapshot and restore,
# and in live runs before every timed build.
# WARM_EDIT_COLD=1 adds a repeated cold scenario that restores each tool's state
# from before its seed build. WARM_EDIT_PEAK_RSS=1 records each build's peak
# resident set size through /usr/bin/time. WARM_EDIT_LOCAL_STATE=0 leaves the
# patched variant without [local_execution_state].
set -euo pipefail
root="$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
die() { printf '%s\n' "$*" >&2; exit 2; }
[[ $# == 3 && -f "$root/$1/project.sh" ]] || die "usage: $0 PROJECT PREPARED_CHECKOUT NEW_RESULTS"
project="$root/$1"
source "$project/project.sh"
isolate_env
[[ ${RUNS:-20} =~ ^[1-9][0-9]*$ ]] || die 'RUNS must be a positive integer'
runs=${RUNS:-20}
[[ -z ${PROFILES:-} ]] || die 'Network profiles are unsupported here; use compare.sh for the proxy matrix.'
[[ -n ${STRUO_BINARY:-} && -x $STRUO_BINARY ]] || die 'Supply an executable STRUO_BINARY.'
prepared="$(realpath "$2")"
[[ $(git -C "$prepared" rev-parse --show-toplevel) == "$prepared" ]] || die 'Input must be a checkout root.'
[[ $revision =~ ^[0-9a-f]{40}$ ]] || die 'project.sh must pin a full revision.'
[[ $(git -C "$prepared" rev-parse HEAD) == "$revision" ]] || die 'Prepared checkout HEAD differs from the pinned revision.'
[[ -z $(git -C "$prepared" ls-files --others --exclude-standard) ]] || die 'Prepared setup has untracked files; track them before running.'
[[ -z $(git -C "$prepared" ls-files --stage | awk '$1 == "160000" {print}') ]] || die 'Submodules require a dedicated snapshot adapter.'
[[ ! -e $3 && ! -L $3 ]] || die 'Results path exists; refusing to overwrite evidence.'
mkdir "$3"
results="$(realpath "$3")"
# Resolve symlinks such as macOS's /var -> /private/var, so edit paths compare.
state="$(realpath "$(mktemp -d "${TMPDIR:-/tmp}/head-start-warm.XXXXXXXX")")"
# Only the mktemp directory is disposable. Preserve caller input and results,
# including failed measurements. The root inode survives every snapshot restore.
trap 'rm -rf -- "$state"' EXIT
mkdir -p "$results/raw" "$state/bin" "$state/config/struo" "$state/cache" "$state/logs"
cp "$STRUO_BINARY" "$state/bin/patched"
variants=(native patched)
if [[ -n ${BASELINE_STRUO_BINARY:-} ]]; then
  [[ -x $BASELINE_STRUO_BINARY ]] || die 'BASELINE_STRUO_BINARY is not executable.'
  cp "$BASELINE_STRUO_BINARY" "$state/bin/baseline"
  variants+=(baseline)
fi
competitor_dirs=()
if declare -F competitor_build >/dev/null; then
  [[ -n ${competitor_name:-} && -n ${competitor_version:-} ]] || die 'competitor_build needs competitor_name and competitor_version.'
  read -r -a competitor_dirs <<<"${competitor_state:-}"
  for dir in "${competitor_dirs[@]}"; do
    [[ $dir == /* && $dir != *..* && $dir != / && $dir != "$HOME" && ! -L $dir ]] || die "Unsafe competitor_state directory: $dir"
  done
  variants+=(competitor)
fi
cp "$project/project.sh" "$results/project.sh"
cp "$root/warm-edit.sh" "$root/warm-edit-summary.mjs" "$results/"
git -C "$prepared" diff HEAD --binary >"$results/setup.patch"
git -C "$root" rev-parse HEAD >"$results/harness-revision.txt"
git -C "$root" diff HEAD --binary >"$results/harness-source.patch"
source_root="$(git -C "$root" rev-parse --show-toplevel)"
while IFS= read -r -d '' file; do
  git -C "$source_root" diff --no-index --binary -- /dev/null "$file" >>"$results/harness-source.patch" || [[ $? == 1 ]]
done < <(git -C "$source_root" ls-files --others --exclude-standard -z -- crates rfcs web/priv/docs)
work="$state/work"
git clone --quiet --no-hardlinks "$prepared" "$work"
git -C "$work" checkout --quiet --detach "$revision"
if [[ -s $results/setup.patch ]]; then git -C "$work" apply "$results/setup.patch"; fi
git -C "$work" add -A
[[ ! -L $work ]] || die 'Refusing a non-disposable workspace.'
[[ ! -L $work/struo.toml ]] || die 'Refusing a symlinked workspace configuration.'
[[ ! -e $work/struo.toml ]] || ! grep -q 'local_execution_state' "$work/struo.toml" || die 'Prepared configuration already sets local_execution_state.'
export XDG_CONFIG_HOME="$state/config" XDG_CACHE_HOME="$state/cache" XDG_STATE_HOME="$state/logs"
unset STRUO_CACHE_READ_ONLY
export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
# Do not export CARGO_INCREMENTAL=0: isolate_env restores native profile defaults.
export WARM_EDIT_RESULTS="$results"
(cd "$work" && sh -c "$native_fetch") >"$results/raw/fetch.stdout" 2>"$results/raw/fetch.stderr"
(cd "$work" && sh -c "$native_version") >"$results/native-version.txt" 2>&1
rustc --version --verbose >"$results/rustc-version.txt" 2>&1
if [[ " ${variants[*]} " == *" competitor "* ]]; then
  printf '%s\n' "$competitor_name" >"$results/competitor-name.txt"
  (cd "$work" && sh -c "$competitor_version") >"$results/competitor-version.txt" 2>&1
  for dir in "${competitor_dirs[@]}"; do mkdir -p "$dir"; done
  export WARM_EDIT_COMPETITOR_STATE="${competitor_state:-}"
fi
node "$root/warm-edit-summary.mjs" meta "$results" "$state/bin" "$work" \
  "$revision" "$root_target" "$runs" "$setup_notes" "$native_build" "$edits"
[[ -s $results/meta.json ]] || die 'Metadata wrapper produced no evidence.'
settle_competitor() {
  if declare -F competitor_settle >/dev/null; then competitor_settle; fi
}
snapshot() {
  settle_competitor
  mkdir -p "$state/snapshots/$1"
  tar --format pax -cpf - -C "$work" . | gzip -1 >"$state/snapshots/$1/work.tar.gz"
  tar --format pax -cpf - -C "$state/cache" . | gzip -1 >"$state/snapshots/$1/cache.tar.gz"
  for i in "${!competitor_dirs[@]}"; do
    tar --format pax -cpf - -C "${competitor_dirs[$i]}" . | gzip -1 >"$state/snapshots/$1/competitor-$i.tar.gz"
  done
}
restore() {
  [[ $work == "$state/work" && -d $state/snapshots/$1 ]] || die 'Unsafe snapshot destination.'
  settle_competitor
  if declare -F competitor_stop >/dev/null; then competitor_stop; fi
  find "$work" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
  find "$state/cache" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
  gzip -dc "$state/snapshots/$1/work.tar.gz" | tar -xpf - -C "$work"
  gzip -dc "$state/snapshots/$1/cache.tar.gz" | tar -xpf - -C "$state/cache"
  for i in "${!competitor_dirs[@]}"; do
    find "${competitor_dirs[$i]}" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
    gzip -dc "$state/snapshots/$1/competitor-$i.tar.gz" | tar -xpf - -C "${competitor_dirs[$i]}"
  done
}
measure() {
  local tool=$1 scenario=$2 round=$3 label="$2--$1--$3" build
  mkdir "$results/raw/$label"
  export XDG_STATE_HOME="$results/raw/$label/logs"
  if [[ $tool == native ]]; then build=(sh -c "$native_build")
  elif [[ $tool == competitor ]]; then build=(bash -c 'source "$1"; isolate_env; competitor_build' competitor "$results/project.sh")
  else build=("$state/bin/$tool" -C "$work" build "$root_target" --quiet); fi
  # warm_edit_exercise TOOL runs the built program inside the timer, for tools
  # that defer compilation until the program runs.
  if declare -F warm_edit_exercise >/dev/null; then
    build=(bash -c '"${@:3}" && { source "$1"; warm_edit_exercise "$2"; }' exercise "$results/project.sh" "$tool" "${build[@]}")
  fi
  node "$root/warm-edit-summary.mjs" measure "$results" "$work" "$tool" "$scenario" "$round" "${build[@]}"
  [[ -s $results/raw/$label/time.json ]] || die 'Measurement wrapper produced no timing evidence.'
}
edit_round() {
  if declare -F warm_edit_mutate >/dev/null; then warm_edit_mutate "$1" "$2"
  else printf '\n%s paired warm edit %s\n' "${WARM_EDIT_COMMENT_PREFIX:-//}" "$2" >>"$1"; fi
}
snapshot source
scenarios=()
[[ ${WARM_EDIT_COLD:-0} == 1 ]] && scenarios+=(cold)
scenarios+=(no-op)
read -r -a edit_files <<<"$edits"
[[ ${#edit_files[@]} -ge 2 ]] || die 'Configure at least a leaf and a core edit.'
for i in "${!edit_files[@]}"; do
  file=${edit_files[$i]}
  [[ $file != /* && $file != *..* && -f $work/$file && ! -L $work/$file ]] || die "Unsafe or missing edit: $file"
  [[ $(realpath "$work/$file") == "$work/"* ]] || die "Edit escapes the disposable checkout: $file"
  scenarios+=("first-edit-$i" "sequence-edit-$i")
done
behavior=false
if declare -F warm_edit_apply >/dev/null && declare -F warm_edit_revert >/dev/null && declare -F warm_edit_assert >/dev/null; then
  behavior=true
  scenarios+=(behavior)
fi
output_only=false
if declare -F warm_edit_drop_state >/dev/null; then
  output_only=true
  scenarios+=(output-only-local-first-edit)
fi
printf 'behavioral_fixture=%s\noutput_only_local_fixture=%s\nshared_restore=false\n' "$behavior" "$output_only" >"$results/fixtures.txt"
prepare_tool() {
  if [[ $1 == patched && ${WARM_EDIT_LOCAL_STATE:-1} == 1 ]]; then
    printf '\n[local_execution_state]\nenabled = true\nmax_size = "2GiB"\n' >>"$work/struo.toml"
  fi
  if [[ -f $work/struo.toml ]]; then cp "$work/struo.toml" "$results/$1-struo.toml"; fi
  if [[ $1 == competitor ]] && declare -F competitor_reset >/dev/null; then
    (cd "$work" && competitor_reset) >"$results/raw/competitor-reset.log" 2>&1
  fi
}
round_order() {
  # Rotate a forward/reversed tool order. Every two-tool pair changes direction;
  # with an optional third tool use a six-round balanced Latin/reverse cycle.
  order=()
  local n=${#variants[@]} j index
  for ((j=0; j<n; j++)); do
    index=$(( (j + ($1-1)/2) % n ))
    if (( $1 % 2 == 0 )); then index=$(( n-1-index )); fi
    order+=("${variants[$index]}")
  done
}
record_patch() {
  # Source-only patch evidence must match across tools, excluding the opt-in config.
  git -C "$work" diff HEAD --binary -- . ':!struo.toml' >"$results/raw/$1--$2--$3.patch"
  if [[ $2 == "${order[0]}" ]]; then reference="$results/raw/$1--$2--$3.patch";
  else cmp "$reference" "$results/raw/$1--$2--$3.patch" || die 'Tools received different source edits.'; fi
}
# WARM_EDIT_LIVE=1 keeps one checkout per tool for the whole run and never
# snapshots or restores it, so daemons, inodes and caches a tool keeps between
# commands survive, as in daily use. Edits accumulate across rounds. Each tool
# also keeps its own cache directory, so Struo variants never share a CAS.
if [[ ${WARM_EDIT_LIVE:-0} == 1 ]]; then
  restore source
  for tool in "${variants[@]}"; do
    mkdir "$state/live-$tool" "$state/live-cache-$tool"
    tar --format pax -cpf - -C "$state/work" . | tar -xpf - -C "$state/live-$tool"
  done
  for tool in "${variants[@]}"; do
    work="$state/live-$tool"
    export XDG_CACHE_HOME="$state/live-cache-$tool"
    prepare_tool "$tool"
    settle_competitor
    measure "$tool" seed 0
  done
  for ((round=1; round<=runs; round++)); do
    round_order "$round"
    for scenario in live-no-op "${scenarios[@]}"; do
      [[ $scenario == live-no-op || $scenario == sequence-edit-* ]] || continue
      [[ $scenario == live-no-op ]] || scenario="live-edit-${scenario##*-}"
      for tool in "${order[@]}"; do
        work="$state/live-$tool"
        export XDG_CACHE_HOME="$state/live-cache-$tool"
        settle_competitor
        if [[ $scenario == live-edit-* ]]; then (cd "$work" && edit_round "${edit_files[${scenario##*-}]}" "$round"); fi
        record_patch "$scenario" "$tool" "$round"
        measure "$tool" "$scenario" "$round"
      done
    done
  done
  work="$state/work"
  node "$root/warm-edit-summary.mjs" summarize "$results"
  printf 'Results: %s/RESULTS.md\n' "$results"
  exit 0
fi
for tool in "${variants[@]}"; do
  restore source
  prepare_tool "$tool"
  snapshot "$tool-cold"
  measure "$tool" seed 0
  snapshot "$tool-seed"
  for i in "${!edit_files[@]}"; do snapshot "$tool-sequence-$i"; done
done
for ((round=1; round<=runs; round++)); do
  round_order "$round"
  for scenario in "${scenarios[@]}"; do
    for tool in "${order[@]}"; do
      seed="$tool-seed"
      if [[ $scenario == sequence-edit-* ]]; then seed="$tool-sequence-${scenario##*-}"; fi
      if [[ $scenario == cold ]]; then seed="$tool-cold"; fi
      restore "$seed"
      (
        cd "$work"
        case "$scenario" in
          first-edit-*|sequence-edit-*) edit_round "${edit_files[${scenario##*-}]}" "$round" ;;
          output-only-local-first-edit)
            warm_edit_drop_state "$tool" >"$results/raw/drop-state--$tool--$round.log" 2>&1
            # Reuse outputs without claiming compiler warmth; restoration is untimed.
            measure "$tool" output-only-local-no-op "$round"
            edit_round "${edit_files[0]}" "$round" ;;
          behavior) warm_edit_apply "$round" >"$results/raw/apply--$tool--$round.log" 2>&1 ;;
        esac
      )
      record_patch "$scenario" "$tool" "$round"
      measure "$tool" "$scenario" "$round"
      if [[ $scenario == behavior ]]; then
        (cd "$work" && warm_edit_assert "$tool" changed && warm_edit_revert "$round") >"$results/raw/revert--$tool--$round.log" 2>&1
        git -C "$work" diff HEAD --binary -- . ':!struo.toml' >"$state/reverted.patch"
        git -C "$prepared" diff HEAD --binary -- . ':!struo.toml' >"$state/prepared.patch"
        cmp "$state/reverted.patch" "$state/prepared.patch" || die 'Behavior hook did not exactly revert tracked sources.'
        measure "$tool" behavior-revert "$round"
        (cd "$work" && warm_edit_assert "$tool" restored) >"$results/raw/assert-restored--$tool--$round.log" 2>&1
      fi
      if [[ $scenario == sequence-edit-* ]]; then snapshot "$seed"; fi
    done
  done
done
node "$root/warm-edit-summary.mjs" summarize "$results"
printf 'Results: %s/RESULTS.md\n' "$results"
