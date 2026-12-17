#!/usr/bin/env bash
# Builds, runs and tests this workspace three ways and compares the results:
#
#   bazel       Bazel with the BUILD.bazel, .bzl and MODULE.bazel files.
#   struo-star  Struo with the struo.star files only.
#   zero-bazel  Struo reading the unchanged Bazel files, without Bazel.
#
# Each route gets its own copy of the sources so their files never mix. Every
# route records one result per case, and the script ends with a table that
# says, for each case, whether Struo matched Bazel. Cases under probes/ are
# installed one at a time, because one of the tools is expected to refuse them.
#
# Usage: compare.sh [bazel|struo-star|zero-bazel]...  (default: all three)
#   BAZEL  Bazel launcher, default bazelisk (Bazel version from .bazelversion)
#   STRUO  Struo executable, default struo
# The platform cases assume a Linux x86-64 host.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
BAZEL="${BAZEL:-bazelisk}"
STRUO="${STRUO:-struo}"
scratch="$(mktemp -d)"
trap 'chmod -R u+w "$scratch" 2>/dev/null; rm -rf "$scratch"' EXIT
results="$scratch/results"
mkdir -p "$results"
routes=("$@")
[ ${#routes[@]} -gt 0 ] || routes=(bazel struo-star zero-bazel)

# Copy the shared sources plus the files whose names match one route.
copy() {
  local destination="$1"
  local names=(-name '*.rs' -o -name '*.c' -o -name '*.h' -o -name '*.in' -o -name '*.txt' -o -name mise.toml)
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

# suites ROUTE COMMAND...: run `COMMAND <suite>` for each suite of
# features/suites and record which pass.
suites() {
  local route="$1" line=""
  shift
  for suite in quick not_large everything; do
    if "$@" "$suite" >/dev/null 2>&1; then line+="$suite=passed "; else line+="$suite=failed "; fi
  done
  record "$route" "test_suite tags" "${line% }"
}

# record ROUTE CASE VALUE
record() {
  printf '%s\t%s\n' "$2" "$3" >> "$results/$1"
  printf '%-11s %-24s %s\n' "$1" "$2" "$3"
}

# Install one probe's build files for a route (`bazel` or `star`), run the
# command, and record `accepted` or `rejected`; then remove the build files.
probe() {
  local route="$1" kind="$2" name="$3"
  shift 3
  local file=BUILD.bazel
  [ "$kind" = star ] && file=struo.star
  (cd "$here/probes/$name" && find . -name "$file.probe") | while read -r path; do
    mkdir -p "probes/$name/$(dirname "$path")"
    cp "$here/probes/$name/$path" "probes/$name/${path%.probe}"
  done
  if "$@" >"$scratch/probe.log" 2>&1; then
    record "$route" "probe $name" accepted
  else
    record "$route" "probe $name" rejected
  fi
  find "probes/$name" -name "$file" -delete
}

bazel_route() {
  local w="$scratch/bazel" root="$scratch/bazel-output"
  copy "$w" "*.bazel" "*.bzl" .bazelrc .bazelversion MODULE.bazel.lock
  cd "$w"
  local b=("$BAZEL" "--output_user_root=$root")
  local mode=--//features/flags:mode=opt lto=--//features/flags:lto musl=--platforms=//features/compat:linux_musl
  "${b[@]}" build --symlink_prefix=/ //... >/dev/null 2>&1
  local execroot
  execroot="$("${b[@]}" info execution_root 2>/dev/null)"
  # file TARGET [FLAGS...]: build TARGET with FLAGS and print its one output.
  file() {
    local target="$1"
    shift
    "${b[@]}" build --symlink_prefix=/ "$@" "$target" >/dev/null 2>&1
    cat "$execroot/$("${b[@]}" cquery --output=files "$@" "$target" 2>/dev/null)"
  }
  record bazel stamp "$(file //apps/hello:version)"
  record bazel "run generated tool" "$("${b[@]}" run --symlink_prefix=/ //features/generator:greet 2>/dev/null)"
  record bazel "use generated tool" "$(file //features/generator:message)"
  record bazel debug "$("${b[@]}" run --symlink_prefix=/ //apps/hello 2>/dev/null)"
  record bazel release "$("${b[@]}" run --symlink_prefix=/ --config=release //apps/hello 2>/dev/null)"
  "${b[@]}" test --symlink_prefix=/ //crates/greeting:greeting_test >/dev/null 2>&1 && record bazel test passed
  "${b[@]}" test --symlink_prefix=/ //crates/greeting:all_tests >/dev/null 2>&1 && record bazel "crate test, test_suite" passed
  bazel_suite() { "${b[@]}" test --symlink_prefix=/ "//features/suites:$1"; }
  suites bazel bazel_suite

  record bazel "flags default" "$(file //features/flags:mode_file)"
  record bazel "flags mode=opt" "$(file //features/flags:mode_file "$mode")"
  record bazel "flags mode=opt lto" "$(file //features/flags:mode_file "$mode" "$lto" | tr '\n' ' ')"
  "${b[@]}" build --symlink_prefix=/ //features/select:latest >/dev/null 2>&1
  record bazel "select srcs default" "$(file //features/select:parts)"
  "${b[@]}" build --symlink_prefix=/ "$mode" "$lto" //features/select:latest >/dev/null 2>&1
  record bazel "select srcs opt lto" "$(file //features/select:parts "$mode" "$lto")"
  record bazel "C headers" "$("${b[@]}" run --symlink_prefix=/ //features/report 2>/dev/null)"
  record bazel "native macro" "$(file //features/macros:listing)"

  # Which compat outputs exist after building the package as a whole.
  compat() {
    "${b[@]}" build --symlink_prefix=/ "$@" //features/compat:all >/dev/null 2>&1
    local bin
    bin="$("${b[@]}" info "$@" bazel-bin 2>/dev/null)"
    for out in linux musl uses; do
      [ -f "$bin/features/compat/$out.txt" ] && printf '%s ' "$out"
    done
  }
  record bazel "compat host" "$(compat)"
  record bazel "compat platform" "$(compat "$musl")"
  if "${b[@]}" build --symlink_prefix=/ //features/compat:musl_only >/dev/null 2>&1; then
    record bazel "compat named" accepted
  else
    record bazel "compat named" rejected
  fi

  probe bazel bazel private_header "${b[@]}" build --symlink_prefix=/ //probes/private_header:use
  probe bazel bazel visibility "${b[@]}" build --symlink_prefix=/ //probes/visibility:copy
  probe bazel bazel glob_allow_empty "${b[@]}" build --symlink_prefix=/ //probes/glob_allow_empty:copy
  probe bazel bazel rust_generated "${b[@]}" build --symlink_prefix=/ //probes/rust_generated:gen
  probe bazel bazel crate_build_script "${b[@]}" test --symlink_prefix=/ //probes/crate_build_script:lib_test
  "${b[@]}" shutdown >/dev/null 2>&1 || true
}

struo_star_route() {
  local w="$scratch/struo-star"
  copy "$w" "*.star"
  cd "$w"
  # file TARGET NAME [FLAGS...]: build TARGET with FLAGS and print output NAME.
  file() {
    local target="$1" name="$2"
    shift 2
    rm -rf ".struo/out/$target"
    "$STRUO" build --quiet "$target" "$@" >/dev/null
    cat "$(find ".struo/out/$target" -name "$name")"
  }
  record struo-star stamp "$(file apps/hello/version version.txt)"
  "$STRUO" run features/generator/greet >/dev/null
  record struo-star "run generated tool" "$(cat .struo/out/features/generator/greet/run/stdout.log)"
  record struo-star "use generated tool" "$(file features/generator/message message.txt)"
  "$STRUO" run apps/hello/hello >/dev/null
  record struo-star debug "$(cat .struo/out/apps/hello/hello/run/stdout.log)"
  "$STRUO" run apps/hello/hello --config token=release >/dev/null
  record struo-star release "$(cat .struo/out/apps/hello/hello/cfg-*/run/stdout.log)"
  "$STRUO" test --quiet crates/greeting/greeting_test >/dev/null && record struo-star test passed
  "$STRUO" test --quiet crates/greeting/all_tests >/dev/null && record struo-star "crate test, test_suite" passed
  star_suite() { "$STRUO" test --quiet "features/suites/$1"; }
  suites struo-star star_suite

  record struo-star "flags default" "$(file features/flags/mode_file mode.txt)"
  record struo-star "flags mode=opt" "$(file features/flags/mode_file mode.txt --config mode=opt)"
  record struo-star "flags mode=opt lto" "$(file features/flags/mode_file mode.txt --config mode=opt --config lto=true | tr '\n' ' ')"
  rm -rf .struo/out/features/select
  "$STRUO" build --quiet features/select/latest >/dev/null
  record struo-star "select srcs default" "$(cat "$(find .struo/out/features/select/parts -name parts.txt)")"
  rm -rf .struo/out/features/select
  "$STRUO" build --quiet features/select/latest --config mode=opt --config lto=true >/dev/null
  record struo-star "select srcs opt lto" "$(cat "$(find .struo/out/features/select/parts -name parts.txt)")"
  "$STRUO" run features/report/report >/dev/null
  record struo-star "C headers" "$(cat .struo/out/features/report/report/run/stdout.log)"
  record struo-star "native macro" "$(file features/macros/listing listing.txt)"

  # Which compat outputs exist after building the workspace as a whole, then
  # after building each compat target for the platform.
  compat() {
    for out in linux musl uses; do
      [ -n "$(find .struo/out/features/compat -name "$out.txt" 2>/dev/null)" ] && printf '%s ' "$out"
    done
  }
  rm -rf .struo/out/features/compat
  "$STRUO" build --quiet --all >/dev/null 2>&1 || true
  record struo-star "compat host" "$(compat)"
  rm -rf .struo/out/features/compat
  for target in linux_only musl_only uses_musl; do
    "$STRUO" build --quiet "features/compat/$target" --config platform=linux_musl >/dev/null
  done
  record struo-star "compat platform" "$(compat)"
  if "$STRUO" build --quiet features/compat/musl_only >/dev/null 2>&1; then
    record struo-star "compat named" accepted
  else
    record struo-star "compat named" rejected
  fi

  probe struo-star star private_header "$STRUO" build --quiet probes/private_header/use
  probe struo-star star visibility "$STRUO" build --quiet probes/visibility/copy
  probe struo-star star glob_allow_empty "$STRUO" build --quiet probes/glob_allow_empty/copy
  probe struo-star star rust_generated "$STRUO" build --quiet probes/rust_generated/gen
  probe struo-star star crate_build_script "$STRUO" test --quiet probes/crate_build_script/lib_test
}

zero_bazel_route() {
  local w="$scratch/zero-bazel"
  copy "$w" "*.bazel" "*.bzl" .bazelrc MODULE.bazel.lock
  cd "$w"
  # seed FLAGS...: select Bazel flags on the workspace seed, which is where
  # this route takes them, instead of per run.
  seed() {
    if [ $# -eq 0 ]; then
      rm -f struo.star
      return
    fi
    local list
    list="$(printf '"%s", ' "$@")"
    printf 'bazel_workspace(name = "bazel", native_flags = [%s])\n' "${list%, }" > struo.star
  }
  # file TARGET NAME: build TARGET and print its output NAME.
  file() {
    rm -rf ".struo/out/$1"
    "$STRUO" build --quiet "$1" >/dev/null
    cat "$(find ".struo/out/$1" -name "$2")"
  }
  record zero-bazel stamp "$(file bz_apps_hello_version version.txt)"
  "$STRUO" run bz_features_generator_greet >/dev/null
  record zero-bazel "run generated tool" "$(cat .struo/out/bz_features_generator_greet/run/stdout.log)"
  record zero-bazel "use generated tool" "$(file bz_features_generator_message message.txt)"
  "$STRUO" run bz_apps_hello_hello >/dev/null
  record zero-bazel debug "$(cat .struo/out/bz_apps_hello_hello/run/stdout.log)"
  seed --config=release
  rm -rf .struo/out/bz_apps_hello_hello
  "$STRUO" run bz_apps_hello_hello >/dev/null
  record zero-bazel release "$(cat .struo/out/bz_apps_hello_hello/run/stdout.log)"
  seed
  "$STRUO" test --quiet bz_crates_greeting_greeting_test >/dev/null && record zero-bazel test passed
  "$STRUO" test --quiet bz_crates_greeting_all_tests >/dev/null && record zero-bazel "crate test, test_suite" passed
  zero_suite() { "$STRUO" test --quiet "bz_features_suites_$1"; }
  suites zero-bazel zero_suite

  record zero-bazel "flags default" "$(file bz_features_flags_mode_file mode.txt)"
  seed --//features/flags:mode=opt
  record zero-bazel "flags mode=opt" "$(file bz_features_flags_mode_file mode.txt)"
  seed --//features/flags:mode=opt --//features/flags:lto
  record zero-bazel "flags mode=opt lto" "$(file bz_features_flags_mode_file mode.txt | tr '\n' ' ')"
  seed
  record zero-bazel "select srcs default" "$(file bz_features_select_parts parts.txt)"
  seed --//features/flags:mode=opt --//features/flags:lto
  record zero-bazel "select srcs opt lto" "$(file bz_features_select_parts parts.txt)"
  seed
  "$STRUO" run bz_features_report_report >/dev/null
  record zero-bazel "C headers" "$(cat .struo/out/bz_features_report_report/run/stdout.log)"
  record zero-bazel "native macro" "$(file bz_features_macros_listing listing.txt)"

  probe zero-bazel bazel private_header "$STRUO" build --quiet bz_probes_private_header_use
  probe zero-bazel bazel visibility "$STRUO" build --quiet bz_probes_visibility_copy
  probe zero-bazel bazel glob_allow_empty "$STRUO" build --quiet bz_probes_glob_allow_empty_copy
  probe zero-bazel bazel rust_generated "$STRUO" build --quiet bz_probes_rust_generated_gen
  probe zero-bazel bazel crate_build_script "$STRUO" test --quiet bz_probes_crate_build_script_lib_test

  # Which compat outputs exist after building the workspace as a whole, then
  # after building each compat target for the platform.
  compat() {
    for out in linux musl uses; do
      [ -n "$(find .struo/out -path '*compat*' -name "$out.txt" 2>/dev/null)" ] && printf '%s ' "$out"
    done
  }
  rm -rf .struo/out/bz_features_compat_*
  "$STRUO" build --quiet --all >/dev/null 2>&1 || true
  record zero-bazel "compat host" "$(compat)"
  seed --platforms=//features/compat:linux_musl
  rm -rf .struo/out/bz_features_compat_*
  for target in linux_only musl_only uses_musl; do
    "$STRUO" build --quiet "bz_features_compat_$target" >/dev/null
  done
  record zero-bazel "compat platform" "$(compat)"
  seed
  if "$STRUO" build --quiet bz_features_compat_musl_only >/dev/null 2>&1; then
    record zero-bazel "compat named" accepted
  else
    record zero-bazel "compat named" rejected
  fi
}

for route in "${routes[@]}"; do
  case "$route" in
    bazel) (bazel_route) ;;
    struo-star) (struo_star_route) ;;
    zero-bazel) (zero_bazel_route) ;;
    *) echo "unknown route: $route" >&2; exit 2 ;;
  esac
done

# One row per case: each route's result, and whether it matches Bazel's.
echo
cases="$(cat "$results"/* | cut -f1 | awk '!seen[$0]++')"
printf '%-24s' case
for route in "${routes[@]}"; do printf ' | %-36s' "$route"; done
echo
lookup() {
  [ -f "$results/$1" ] && awk -F '\t' -v c="$2" '$1 == c { print $2; exit }' "$results/$1"
  return 0
}
while IFS= read -r case; do
  printf '%-24s' "$case"
  expected="$(lookup bazel "$case")"
  for route in "${routes[@]}"; do
    value="$(lookup "$route" "$case")"
    if [ -z "$value" ]; then
      value="not run"
    elif [ "$route" != bazel ] && [ -n "$expected" ]; then
      [ "$value" = "$expected" ] && value="$value (same)" || value="$value (differs)"
    fi
    printf ' | %-36s' "$value"
  done
  echo
done <<< "$cases"
