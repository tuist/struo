#!/usr/bin/env bash
# Prepare pristine checkouts and Bazel state for run.py, outside the timer:
#   WORK/base/<project>/plain   upstream at the pinned revision plus the
#                               committed Cargo.lock from lockfiles/
#   WORK/base/<project>/bazel   plus generated rules_rust BUILD files and the
#                               MODULE.bazel.lock its first build writes
#   WORK/bazel-shared           Bazel's install base, plus a repository cache
#                               and disk cache holding only what a throwaway
#                               probe workspace needs: rules_rust, the Rust
#                               toolchain, cargo-bazel, and rules_rust's own
#                               helper binaries. No crate of either project.
# Needs rustc and cargo 1.100.1, bazelisk, and python3 on PATH.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
work="${WORK:-/home/user/bench/cr}"
shared="$work/bazel-shared"
export USE_BAZEL_VERSION=9.3.3 BAZELISK_HOME="$shared/bazelisk"
unset CARGO_INCREMENTAL CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_TEST_DEBUG

declare -A repository=(
  [tracing]=https://github.com/tokio-rs/tracing
  [regex]=https://github.com/rust-lang/regex
)
declare -A revision=(
  [tracing]=501518429e224776e5b1d93f00f857d2ffd581a4
  [regex]=fde4946d4a3cb367338a21493ec91ec7106a12b4
)
# Cargo's dev profile: tracing keeps the defaults; regex sets opt-level = 3.
# Both keep debug = true, which rules_rust does not apply by default.
declare -A bazel_flags=(
  [tracing]=""
  [regex]="build --compilation_mode=opt"
)

bazel_build() {
  local dir=$1 output_base=$2
  shift 2
  (cd "$dir" && bazelisk --install_base="$shared/install" --output_base="$output_base" build \
    --repository_cache="$shared/toolchain-repos" --disk_cache="$shared/tool-disk-cache" "$@" &&
    bazelisk --install_base="$shared/install" --output_base="$output_base" shutdown)
  chmod -R u+w "$output_base" && rm -rf "$output_base"
}

rm -rf "$work/base" "$shared"
mkdir -p "$work/base" "$shared"

probe="$work/probe"
rm -rf "$probe" && mkdir -p "$probe/src"
cat > "$probe/Cargo.toml" <<'EOF'
[package]
name = "probe"
version = "0.0.0"
edition = "2021"

[dependencies]
adler2 = "2"
generic-array = "0.14"
EOF
echo > "$probe/src/lib.rs"
(cd "$probe" && cargo generate-lockfile --quiet)
cat > "$probe/BUILD.bazel" <<'EOF'
load("@crates//:defs.bzl", "all_crate_deps")
load("@rules_rust//rust:defs.bzl", "rust_library")

exports_files(["Cargo.toml", "Cargo.lock"])

rust_library(
    name = "probe",
    srcs = ["src/lib.rs"],
    edition = "2021",
    deps = all_crate_deps(normal = True),
)
EOF
sed -e 's/@NAME@/probe/' -e 's|@MANIFESTS@|"//:Cargo.toml"|' "$here/bazel/MODULE.bazel.in" > "$probe/MODULE.bazel"
cp "$here/bazel/bazelversion" "$probe/.bazelversion"
bazel_build "$probe" "$(mktemp -d)" //:probe
bazel_build "$probe" "$(mktemp -d)" --compilation_mode=opt //:probe
rm -rf "$probe"

for project in tracing regex; do
  plain="$work/base/$project/plain"
  git clone --quiet "${repository[$project]}" "$plain"
  git -C "$plain" checkout --quiet "${revision[$project]}"
  cp "$here/lockfiles/$project.Cargo.lock" "$plain/Cargo.lock"
  metadata="$work/base/$project/metadata.json"
  tree="$work/base/$project/tree.txt"
  (cd "$plain" && cargo metadata --locked --format-version 1 > "$metadata" &&
    cargo tree --locked --workspace -e normal --depth 1 --no-dedupe --prefix depth -f '{p}|{f}' > "$tree")
  bazel="$work/base/$project/bazel"
  cp -a "$plain" "$bazel"
  python3 "$here/bazel/generate.py" "$bazel" "$metadata" "$tree" "${project}_benchmark" -Cdebuginfo=2
  [ -z "${bazel_flags[$project]}" ] || echo "${bazel_flags[$project]}" >> "$bazel/.bazelrc"
  # Builds once against a scratch repository cache so the shared ones keep no
  # crate archives; this writes MODULE.bazel.lock.
  output_base="$(mktemp -d)"
  scratch="$(mktemp -d)"
  cp -a "$shared/toolchain-repos/." "$scratch"
  # crate_universe rewrites Cargo.lock after recording its digest, so the
  # MODULE.bazel.lock of the first evaluation is stale. Evaluating again
  # records the rewritten file, and --lockfile_mode=error proves the locked
  # variant then skips resolution.
  (cd "$bazel" && bazelisk --install_base="$shared/install" --output_base="$output_base" build \
    --repository_cache="$scratch" //... &&
    bazelisk --install_base="$shared/install" --output_base="$output_base" mod deps \
      --lockfile_mode=update --repository_cache="$scratch" &&
    bazelisk --install_base="$shared/install" --output_base="$output_base" build --nobuild \
      --lockfile_mode=error --repository_cache="$scratch" //... &&
    bazelisk --install_base="$shared/install" --output_base="$output_base" shutdown)
  chmod -R u+w "$output_base" "$scratch" && rm -rf "$output_base" "$scratch"
  rm -rf "$bazel/bazel-"*
  test -f "$bazel/MODULE.bazel.lock"
  rm -rf "$plain/target" "$metadata" "$tree"
done
