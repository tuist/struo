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
state="$(mktemp -d "${TMPDIR:-/tmp}/head-start-warm.XXXXXXXX")"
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
[[ ! -L $work/struo.star ]] || die 'Refusing a symlinked workspace configuration.'
[[ ! -e $work/struo.star ]] || ! grep -q 'local_execution_state' "$work/struo.star" || die 'Prepared configuration already sets local_execution_state.'
export XDG_CONFIG_HOME="$state/config" XDG_CACHE_HOME="$state/cache" XDG_STATE_HOME="$state/logs"
unset STRUO_CACHE_READ_ONLY
export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
# Do not export CARGO_INCREMENTAL=0: isolate_env restores native profile defaults.
export WARM_EDIT_RESULTS="$results"
(cd "$work" && sh -c "$native_fetch") >"$results/raw/fetch.stdout" 2>"$results/raw/fetch.stderr"
(cd "$work" && sh -c "$native_version") >"$results/native-version.txt" 2>&1
rustc --version --verbose >"$results/rustc-version.txt" 2>&1
node "$root/warm-edit-summary.mjs" meta "$results" "$state/bin" "$work" \
  "$revision" "$root_target" "$runs" "$setup_notes" "$native_build" "$edits"
[[ -s $results/meta.json ]] || die 'Metadata wrapper produced no evidence.'
snapshot() {
  mkdir -p "$state/snapshots/$1"
  tar --format pax -cpf - -C "$work" . | gzip -1 >"$state/snapshots/$1/work.tar.gz"
  tar --format pax -cpf - -C "$state/cache" . | gzip -1 >"$state/snapshots/$1/cache.tar.gz"
}
restore() {
  [[ $work == "$state/work" && -d $state/snapshots/$1 ]] || die 'Unsafe snapshot destination.'
  find "$work" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
  find "$state/cache" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
  gzip -dc "$state/snapshots/$1/work.tar.gz" | tar -xpf - -C "$work"
  gzip -dc "$state/snapshots/$1/cache.tar.gz" | tar -xpf - -C "$state/cache"
}
measure() {
  local tool=$1 scenario=$2 round=$3 label="$2--$1--$3"
  mkdir "$results/raw/$label"
  export XDG_STATE_HOME="$results/raw/$label/logs"
  if [[ $tool == native ]]; then
    node "$root/warm-edit-summary.mjs" measure "$results" "$work" "$tool" "$scenario" "$round" sh -c "$native_build"
  else
    node "$root/warm-edit-summary.mjs" measure "$results" "$work" "$tool" "$scenario" "$round" "$state/bin/$tool" -C "$work" build "$root_target" --quiet
  fi
  [[ -s $results/raw/$label/time.json ]] || die 'Measurement wrapper produced no timing evidence.'
}
snapshot source
scenarios=(no-op)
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
for tool in "${variants[@]}"; do
  restore source
  if [[ $tool == patched ]]; then
    printf '\nlocal_execution_state(enabled = True, max_size = "2GiB")\n' >>"$work/struo.star"
  fi
  if [[ -f $work/struo.star ]]; then cp "$work/struo.star" "$results/$tool-struo.star"; fi
  measure "$tool" seed 0
  snapshot "$tool-seed"
  for i in "${!edit_files[@]}"; do snapshot "$tool-sequence-$i"; done
done
for ((round=1; round<=runs; round++)); do
  # Rotate a forward/reversed tool order. Every two-tool pair changes direction;
  # with an optional third tool use a six-round balanced Latin/reverse cycle.
  order=()
  n=${#variants[@]}
  for ((j=0; j<n; j++)); do
    index=$(( (j + (round-1)/2) % n ))
    if (( round % 2 == 0 )); then index=$(( n-1-index )); fi
    order+=("${variants[$index]}")
  done
  for scenario in "${scenarios[@]}"; do
    for tool in "${order[@]}"; do
      seed="$tool-seed"
      if [[ $scenario == sequence-edit-* ]]; then seed="$tool-sequence-${scenario##*-}"; fi
      restore "$seed"
      (
        cd "$work"
        case "$scenario" in
          first-edit-*|sequence-edit-*)
            printf '\n%s paired warm edit %s\n' "${WARM_EDIT_COMMENT_PREFIX:-//}" "$round" >>"${edit_files[${scenario##*-}]}" ;;
          output-only-local-first-edit)
            warm_edit_drop_state "$tool" >"$results/raw/drop-state--$tool--$round.log" 2>&1
            # Reuse outputs without claiming compiler warmth; restoration is untimed.
            measure "$tool" output-only-local-no-op "$round"
            printf '\n%s paired warm edit %s\n' "${WARM_EDIT_COMMENT_PREFIX:-//}" "$round" >>"${edit_files[0]}" ;;
          behavior) warm_edit_apply "$round" >"$results/raw/apply--$tool--$round.log" 2>&1 ;;
        esac
      )
      # Source-only patch evidence must match across tools, excluding the opt-in config.
      git -C "$work" diff HEAD --binary -- . ':!struo.star' >"$results/raw/$scenario--$tool--$round.patch"
      if [[ $tool == "${order[0]}" ]]; then reference="$results/raw/$scenario--$tool--$round.patch";
      else cmp "$reference" "$results/raw/$scenario--$tool--$round.patch" || die 'Tools received different source edits.'; fi
      measure "$tool" "$scenario" "$round"
      if [[ $scenario == behavior ]]; then
        (cd "$work" && warm_edit_assert "$tool" changed && warm_edit_revert "$round") >"$results/raw/revert--$tool--$round.log" 2>&1
        git -C "$work" diff HEAD --binary -- . ':!struo.star' >"$state/reverted.patch"
        git -C "$prepared" diff HEAD --binary -- . ':!struo.star' >"$state/prepared.patch"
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
