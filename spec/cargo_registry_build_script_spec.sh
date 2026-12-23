#shellcheck shell=bash

# A checksum-pinned crate served by a local sparse registry.
Describe 'Cargo registry dependency with a build script'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_registry'

  cleanup_registry() {
    if [ -n "${registry_pid:-}" ]; then
      kill "$registry_pid" 2>/dev/null || :
      wait "$registry_pid" 2>/dev/null || :
      unset registry_pid
    fi
    cleanup_workspace
  }

  create_registry_fixture() {
    registry="$SPEC_ROOT/registry"
    mkdir -p "$registry/gen-1.0.0/src" "$WORKSPACE/src" "$WORKSPACE/.cargo"
    cat > "$registry/gen-1.0.0/Cargo.toml" <<'TOML'
[package]
name = "gen"
version = "1.0.0"
edition = "2021"
build = "build.rs"
TOML
    printf 'fn main() { println!("cargo:rustc-env=GEN_VALUE=from-build-script"); }\n' > "$registry/gen-1.0.0/build.rs"
    printf 'pub fn value() -> &\x27static str { env!("GEN_VALUE") }\n' > "$registry/gen-1.0.0/src/lib.rs"
    mkdir -p "$registry/crates/gen/1.0.0" "$registry/index/3/g"
    tar -czf "$registry/crates/gen/1.0.0/download" -C "$registry" gen-1.0.0
    checksum="$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$registry/crates/gen/1.0.0/download")"
    printf '{"name":"gen","vers":"1.0.0","deps":[],"cksum":"%s","features":{},"yanked":false}\n' "$checksum" > "$registry/index/3/g/gen"
    cat > "$SPEC_ROOT/server.py" <<'PY'
import http.server
import os
from pathlib import Path
import sys

os.chdir(sys.argv[1])
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler)
Path(sys.argv[2]).write_text(f"http://127.0.0.1:{server.server_port}")
server.serve_forever()
PY
    start_python_server "$SPEC_ROOT/server.py" "$registry" "$SPEC_ROOT/registry-url" > "$SPEC_ROOT/registry.log" 2>&1 &
    registry_pid=$!
    wait_for_server_file "$SPEC_ROOT/registry-url" "$registry_pid" || return
    registry_url="$(cat "$SPEC_ROOT/registry-url")"
    printf '{"dl":"%s/crates"}' "$registry_url" > "$registry/index/config.json"
    cat > "$WORKSPACE/.cargo/config.toml" <<TOML
[source.crates-io]
replace-with = "fixture"
[source.fixture]
registry = "sparse+$registry_url/index/"
TOML
    cat > "$WORKSPACE/Cargo.toml" <<'TOML'
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[dependencies]
gen = "1"
TOML
    cat > "$WORKSPACE/Cargo.lock" <<TOML
version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = [
 "gen",
]

[[package]]
name = "gen"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "$checksum"
TOML
    printf 'fn main() { println!("{}", gen::value()); }\n' > "$WORKSPACE/src/main.rs"
    cat > "$WORKSPACE/struo.star" <<'STAR'
cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml"],
)
STAR
  }

  build_and_run() {
    struo build cargo_app_bin_app --quiet >/dev/null || return
    "$WORKSPACE/.struo/out/cargo_app_bin_app/app"
  }

  # The second build starts without `.struo`, so the source snapshot is a
  # cache hit whose files are not on disk when the build script's compile
  # action hashes `source/build.rs`.
  build_cold_then_from_cache() {
    create_registry_fixture
    build_and_run || return
    rm -rf "$WORKSPACE/.struo"
    build_and_run
  }

  It 'extracts the crate source before compiling its build script, cold and from cache'
    When call build_cold_then_from_cache
    The status should be success
    The output should equal 'from-build-script
from-build-script'
  End

  fingerprint_cargo_checkouts() {
    create_registry_fixture || return
    rm "$WORKSPACE/struo.star" "$WORKSPACE/Cargo.lock" || return
    printf '\n[workspace]\nmembers = ["left/member"]\n' >> "$WORKSPACE/Cargo.toml"
    mkdir -p "$WORKSPACE/left/member/src" || return
    printf '[package]\nname = "member"\nversion = "0.1.0"\nedition = "2021"\n' > "$WORKSPACE/left/member/Cargo.toml"
    printf 'pub fn value() -> u32 { 19 }\n' > "$WORKSPACE/left/member/src/lib.rs"
    local first="$WORKSPACE" second="$SPEC_ROOT/other/path/second"
    mkdir -p "$second" || return
    cp -R "$first/." "$second/" || return
    snapshot_cargo_checkout "$first" "$SPEC_ROOT/first" || return
    snapshot_cargo_checkout "$second" "$SPEC_ROOT/second" || return
    diff -q "$SPEC_ROOT/first.targets" "$SPEC_ROOT/second.targets" || return
    diff -q "$SPEC_ROOT/first.gates" "$SPEC_ROOT/second.gates" || return
    mv "$second/left" "$second/right" || return
    sed 's|left/member|right/member|' "$second/Cargo.toml" > "$second/Cargo.toml.tmp"
    mv "$second/Cargo.toml.tmp" "$second/Cargo.toml" || return
    rm -rf "$second/.struo"
    snapshot_cargo_checkout "$second" "$SPEC_ROOT/moved" || return
    # Moving `left/member` changes only its build and test lowering gates.
    [ "$(comm -23 "$SPEC_ROOT/second.gates" "$SPEC_ROOT/moved.gates" | wc -l)" -eq 2 ] &&
      [ "$(comm -13 "$SPEC_ROOT/second.gates" "$SPEC_ROOT/moved.gates" | wc -l)" -eq 2 ]
  }

  snapshot_cargo_checkout() (
    WORKSPACE="$1"
    local report="$2"
    export XDG_CACHE_HOME="$report.cache" STRUO_CHANGE_TRACKER=0 LC_ALL=C
    if struo --format json query graph-fingerprint > "$report.cold" 2>&1; then return 1; fi
    grep -q 'deferred_graph_incomplete' "$report.cold" || return
    struo build cargo --quiet >/dev/null || return
    struo --format json query graph-fingerprint > "$report.fp" || return
    jq -ec '[.components[] | select(.category == "target")] | select(length > 0)' "$report.fp" > "$report.targets" || return
    struo --format json query targets > "$report.graph" || return
    jq -er 'map(select(.kind == "cargo_graph_definitions").id) | select(length >= 3) | sort[]' "$report.graph" > "$report.gates"
  )

  It 'keeps native Cargo registry target hashes equal across checkout paths'
    When call fingerprint_cargo_checkouts
    The status should be success
    The output should equal ''
  End
End
