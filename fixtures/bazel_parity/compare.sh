#!/usr/bin/env bash
# Builds, runs and tests this workspace three ways and compares the results:
#
#   bazel       Bazel with the BUILD.bazel, .bzl and MODULE.bazel files.
#   struo-star  Struo with the struo.star files only.
#   zero-bazel  Struo reading the unchanged Bazel files, without Bazel.
#
# Each route gets its own copy of the sources so their files never mix.
# Usage: compare.sh [bazel|struo-star|zero-bazel]...  (default: all three)
#   BAZEL  Bazel launcher, default bazelisk (Bazel version from .bazelversion)
#   STRUO  Struo executable, default struo
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
BAZEL="${BAZEL:-bazelisk}"
STRUO="${STRUO:-struo}"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
routes=("$@")
[ ${#routes[@]} -gt 0 ] || routes=(bazel struo-star zero-bazel)

# Copy the shared sources plus the files whose names match one route.
copy() {
  local destination="$1" names=(-name '*.rs' -o -name '*.c' -o -name '*.h' -o -name mise.toml)
  shift
  for name in "$@"; do
    names+=(-o -name "$name")
  done
  mkdir -p "$destination"
  (cd "$here" && find . -type f \( "${names[@]}" \) -not -path './.struo/*' -not -path './bazel-*') |
    while read -r path; do
      mkdir -p "$destination/$(dirname "$path")"
      cp "$here/$path" "$destination/$path"
    done
  (cd "$destination" && { mise trust -q mise.toml 2>/dev/null || true; })
}

report() {
  printf '%-11s %-8s %s\n' "$1" "$2" "$3"
}

bazel_route() {
  local w="$scratch/bazel" root="$scratch/bazel-output"
  copy "$w" "*.bazel" "*.bzl" .bazelrc .bazelversion MODULE.bazel.lock
  cd "$w"
  local b=("$BAZEL" "--output_user_root=$root")
  "${b[@]}" build --symlink_prefix=/ //... >/dev/null 2>&1
  local execroot stamp
  execroot="$("${b[@]}" info execution_root 2>/dev/null)"
  stamp="$("${b[@]}" cquery --output=files //apps/hello:version 2>/dev/null)"
  report bazel stamp "$(cat "$execroot/$stamp")"
  report bazel debug "$("${b[@]}" run --symlink_prefix=/ //apps/hello 2>/dev/null)"
  report bazel release "$("${b[@]}" run --symlink_prefix=/ --config=release //apps/hello 2>/dev/null)"
  "${b[@]}" test --symlink_prefix=/ //crates/greeting:greeting_test >/dev/null 2>&1 && report bazel test passed
  "${b[@]}" shutdown >/dev/null 2>&1 || true
}

struo_star_route() {
  local w="$scratch/struo-star"
  copy "$w" "*.star"
  cd "$w"
  "$STRUO" build --quiet apps/hello/version >/dev/null
  report struo-star stamp "$(cat "$(find .struo/out/apps/hello/version -name version.txt)")"
  "$STRUO" run apps/hello/hello >/dev/null
  report struo-star debug "$(cat .struo/out/apps/hello/hello/run/stdout.log)"
  "$STRUO" run apps/hello/hello --config token=release >/dev/null
  report struo-star release "$(cat .struo/out/apps/hello/hello/cfg-*/run/stdout.log)"
  "$STRUO" test --quiet crates/greeting/greeting_test >/dev/null && report struo-star test passed
}

zero_bazel_route() {
  local w="$scratch/zero-bazel"
  copy "$w" "*.bazel" "*.bzl" .bazelrc MODULE.bazel.lock
  cd "$w"
  "$STRUO" build --quiet bz_apps_hello_version >/dev/null
  report zero-bazel stamp "$(cat "$(find .struo/out/bz_apps_hello_version -name version.txt)")"
  "$STRUO" run bz_apps_hello_hello >/dev/null
  report zero-bazel debug "$(cat .struo/out/bz_apps_hello_hello/run/stdout.log)"
  # Named .bazelrc configs are selected on the workspace seed, not per run.
  printf 'bazel_workspace(name = "bazel", native_flags = ["--config=release"])\n' > struo.star
  rm -rf .struo/out/bz_apps_hello_hello
  "$STRUO" run bz_apps_hello_hello >/dev/null
  report zero-bazel release "$(cat .struo/out/bz_apps_hello_hello/run/stdout.log)"
  rm struo.star
  "$STRUO" test --quiet bz_crates_greeting_greeting_test >/dev/null && report zero-bazel test passed
}

for route in "${routes[@]}"; do
  case "$route" in
    bazel) (bazel_route) ;;
    struo-star) (struo_star_route) ;;
    zero-bazel) (zero_bazel_route) ;;
    *) echo "unknown route: $route" >&2; exit 2 ;;
  esac
done
