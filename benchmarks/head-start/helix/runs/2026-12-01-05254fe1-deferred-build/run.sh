#!/usr/bin/env bash
set -euo pipefail

repo=$(git rev-parse --show-toplevel)
results=$(dirname "$(realpath "$0")")
project=$repo/benchmarks/head-start/helix
source "$project/project.sh"
isolate_env
work=$(realpath "$1")
binary=$(realpath "$2")
arm=$3
mode=$4
rounds=${5:-20}
export XDG_CONFIG_HOME="$work/config" XDG_STATE_HOME="$work/state" XDG_CACHE_HOME="$work/cache"
export STRUO_CACHE_PROVIDER=local
unset STRUO_CHANGE_TRACKER
cd "$work/helix"
test "$(git rev-parse HEAD)" = "$revision"
mkdir -p "$results/raw/$arm"
raw="$results/raw/$arm"
if [[ ! -e $raw/samples.tsv ]]; then
  printf 'scenario\tround\ttool\torder\twall_s\tuser_s\tsys_s\tstatus\n' > "$raw/samples.tsv"
  git diff HEAD --binary > "$raw/setup.patch"
  cp struo.toml "$raw/struo.toml"
  {
    date -u +%FT%TZ
    git -C "$repo" rev-parse HEAD
    git rev-parse HEAD
    git remote get-url origin
    sha256sum Cargo.lock "$binary"
    sha256sum "$project/project.sh"
    cargo -Vv
    rustc -Vv
    "$binary" --version
    uname -a
    lscpu
    free -b
    df -B1 . "$work"
    printf 'native: %s\nstruo: %s build %s --quiet\n' "$native_build" "$binary" "$root_target"
  } > "$raw/provenance.txt"
fi
sha256sum "$binary" | grep -Fxf - "$raw/provenance.txt" >/dev/null
TIMEFORMAT=$'%3R\t%3U\t%3S'

measure() {
  local scenario=$1 round=$2 tool=$3 order=$4 status=0 log
  local stem="$raw/$1-$2-$3"
  local -a command
  test ! -e "$stem.time"
  if [[ $tool == cargo ]]; then
    read -ra command <<< "$native_build"
  else
    command=("$binary" build "$root_target" --quiet)
  fi
  touch "$stem.start"
  { time "${command[@]}" > "$stem.stdout" 2> "$stem.stderr"; } 2> "$stem.time" || status=$?
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$scenario" "$round" "$tool" "$order" "$(cat "$stem.time")" "$status" >> "$raw/samples.tsv"
  if [[ -d $XDG_STATE_HOME/struo/logs ]]; then
    while IFS= read -r -d '' log; do
      gzip -c "$log" > "$stem.$(basename "$log").gz"
    done < <(find "$XDG_STATE_HOME/struo/logs" -type f -newer "$stem.start" -print0)
  fi
  rm "$stem.start"
  cat "$stem.time"
  if (( status != 0 )); then cat "$stem.stderr" >&2; fi
  return "$status"
}

version() {
  local name=$1 tool=$2 exe=target/debug/hx
  [[ $tool == cargo ]] || exe=".struo/out/$root_target/hx"
  "$exe" --version | tee "$raw/$name-$tool.version"
}

pair() {
  local scenario=$1 round=$2 first=cargo second=struo order=1 tool
  if (( round % 2 == 0 )); then first=struo; second=cargo; fi
  for tool in "$first" "$second"; do
    measure "$scenario" "$round" "$tool" "$order"
    case $scenario in
      leaf|core|semantic|revert) measure "$scenario-repeat" "$round" "$tool" "$order" ;;
    esac
    order=2
  done
}

read -ra edit_files <<< "$edits"
case $mode in
  seed)
    test ! -e target && test ! -e .struo && test ! -e "$XDG_CACHE_HOME"
    pair seed 1
    version seed cargo
    version seed struo
    cmp "$raw/seed-cargo.version" "$raw/seed-struo.version"
    ;;
  resume)
    measure resume 1 struo 1
    version seed cargo
    version seed struo
    cmp "$raw/seed-cargo.version" "$raw/seed-struo.version"
    ;;
  profile|paired)
    for ((round=1; round<=rounds; round++)); do pair no-op "$round"; done
    for scenario in leaf core; do
      file=${edit_files[0]}
      [[ $scenario == leaf ]] || file=${edit_files[1]}
      for ((round=1; round<=rounds; round++)); do
        printf '\n// Paired deferred-build %s %s\n' "$scenario" "$round" >> "$file"
        git diff HEAD --binary -- . ':!struo.toml' > "$raw/$scenario-$round.patch"
        pair "$scenario" "$round"
      done
      [[ $mode != profile ]] || break
    done
    ;;
  semantic)
    file=helix-term/src/main.rs
    test -z "$(git diff HEAD -- "$file")"
    sed 's/println!("helix {}", VERSION_AND_GIT_HASH);/println!("helix-benchmark {}", VERSION_AND_GIT_HASH);/' "$file" > "$raw/main.edited"
    cmp -s "$raw/main.edited" "$file" && exit 2
    cat "$raw/main.edited" > "$file"
    rm "$raw/main.edited"
    git diff HEAD --binary -- "$file" > "$raw/semantic.patch"
    pair semantic 1
    for tool in cargo struo; do
      version semantic "$tool"
      grep -Fx 'helix-benchmark 25.07.1 (1a3fdfda)' "$raw/semantic-$tool.version"
    done
    git restore --source=HEAD -- "$file"
    pair revert 2
    for tool in struo cargo; do
      version revert "$tool"
      cmp "$raw/seed-$tool.version" "$raw/revert-$tool.version"
    done
    ;;
  *) exit 2 ;;
esac
