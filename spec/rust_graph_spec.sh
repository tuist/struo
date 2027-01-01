#shellcheck shell=bash
# End-to-end specs for Rust graph targets.

Describe 'rust graph'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  rust_toolchain_unavailable() {
    command -v cargo >/dev/null 2>&1 || return 0
    command -v rustc >/dev/null 2>&1 || return 0
    return 1
  }

  It 'reuses a direct test in the first loop at a committed tree'
    rust_toolchain_unavailable && Skip 'cargo and rustc are required'
    mkdir -p "$WORKSPACE/src"
    echo '#[test] fn passes() {}' > "$WORKSPACE/src/lib.rs"
    cat > "$WORKSPACE/struo.star" <<'STAR'
rust_library(name = "cart", srcs = ["src/lib.rs"], edition = "2021")
rust_test(name = "cart_tests", crate = "./cart")
loop(name = "check", base_branch = "main", steps = [
    test(["cart_tests"]),
    ask_person("plan", question = "OK?", sees = ["test"]),
])
STAR
    git -C "$WORKSPACE" init -qb main
    git -C "$WORKSPACE" add .
    git -C "$WORKSPACE" -c user.name=test -c user.email=test@example.org commit -qm initial
    check_loop() {
      struo test cart_tests >/dev/null 2>&1 || return
      struo run check
    }
    When call check_loop
    The status should be success
    The stdout should include 'passed  1/1 from cache'
  End

  create_generated_native_fixture() {
    mkdir -p "$WORKSPACE/crates/helper/src" "$WORKSPACE/crates/native/src" "$WORKSPACE/crates/app/src"
    : > "$WORKSPACE/struo.star"
    cat >> "$WORKSPACE/struo.star" <<'STAR'

def crates_helper():
    rust_library(name = "helper", srcs = ["src/**/*.rs"])

directory("crates/helper", crates_helper)
STAR
    printf 'pub fn value() -> u32 { 7 }\npub fn offset() -> u32 { 1 }\n' > "$WORKSPACE/crates/helper/src/lib.rs"
    cat >> "$WORKSPACE/struo.star" <<'STAR'

def crates_native():
    rust_library(
        name = "native",
        srcs = ["src/**/*.rs"],
        dependencies = {"build_deps": ["../helper/helper"]},
        build_script = "build.rs",
        build_script_tools = ["cc", "ar"],
        rustc_env = {"CARGO_MANIFEST_LINKS": "generated"},
    )

directory("crates/native", crates_native)
STAR
    cat > "$WORKSPACE/crates/native/build.rs" <<'RS'
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("generated.rs"), format!("pub const OFFSET: u32 = {};\n", helper::offset())).unwrap();
    fs::write(out.join("native.c"), format!("unsigned generated_value(void) {{ return {}; }}\n", helper::value())).unwrap();
    assert!(Command::new("cc").arg("-c").arg(out.join("native.c")).arg("-o").arg(out.join("native.o")).status().unwrap().success());
    assert!(Command::new("ar").env("ZERO_AR_DATE", "1").arg("crs").arg(out.join("libgenerated.a")).arg(out.join("native.o")).status().unwrap().success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static:-bundle=generated");
    println!("cargo:include={}", out.display());
}
RS
    cat > "$WORKSPACE/crates/native/src/lib.rs" <<'RS'
include!(concat!(env!("OUT_DIR"), "/generated.rs"));
extern "C" { fn generated_value() -> u32; }
pub fn value() -> u32 { (unsafe { generated_value() }) + OFFSET }
RS
    cat >> "$WORKSPACE/struo.star" <<'STAR'

def crates_app():
    rust_binary(
        name = "app",
        srcs = ["src/**/*.rs"],
        deps = ["../native/native"],
        build_script = "build.rs",
    )

directory("crates/app", crates_app)
STAR
    cat > "$WORKSPACE/crates/app/build.rs" <<'RS'
use std::{env, fs, path::PathBuf};

fn main() {
    let include = PathBuf::from(env::var_os("DEP_GENERATED_INCLUDE").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::copy(include.join("generated.rs"), out.join("generated.rs")).unwrap();
}
RS
    cat > "$WORKSPACE/crates/app/src/main.rs" <<'RS'
include!(concat!(env!("OUT_DIR"), "/generated.rs"));
fn main() { println!("{}", native::value() + OFFSET); }
RS
  }

  rebuild_with_unchanged_generated_files() {
    struo build crates/native/native --quiet >/dev/null || return
    printf 'pub fn value() -> u32 { 7 }\npub fn offset() -> u32 { 1 }\npub fn unrelated() -> u32 { 99 }\n' > "$WORKSPACE/crates/helper/src/lib.rs"
    struo build crates/native/native --quiet >/dev/null || return
    struo --format json query evidence crates/native/native:build --limit 100 |
      jq -r '
        def compilation: any(.outputs | keys[]; endswith(".rlib"));
        def generation: any(.outputs | keys[]; endswith("/build-script.stdout"));
        (map(select(generation and (compilation | not))) | max_by(.created_at_unix_ms).cache),
        (map(select(compilation and (generation | not))) | max_by(.created_at_unix_ms).cache)'
  }

  rebuild_with_changed_native_library() {
    struo build crates/app/app --quiet >/dev/null || return
    "$WORKSPACE/.struo/out/crates/app/app/app" || return
    printf 'pub fn value() -> u32 { 23 }\npub fn offset() -> u32 { 1 }\n' > "$WORKSPACE/crates/helper/src/lib.rs"
    struo build crates/app/app --quiet >/dev/null || return
    "$WORKSPACE/.struo/out/crates/app/app/app" || return
    printf 'pub fn value() -> u32 { 23 }\npub fn offset() -> u32 { 100 }\n' > "$WORKSPACE/crates/helper/src/lib.rs"
    struo build crates/app/app --quiet >/dev/null || return
    "$WORKSPACE/.struo/out/crates/app/app/app" || return
    rm -rf "$WORKSPACE/.struo/out"
    struo --format json build crates/app/app > "$SPEC_ROOT/restored.json" || return
    jq -r '.cache' "$SPEC_ROOT/restored.json" || return
    "$WORKSPACE/.struo/out/crates/app/app/app"
  }

  It 'reuses Rust compilation when a rebuilt generator produces identical files'
    rust_toolchain_unavailable && Skip 'cargo and rustc are required'
    create_generated_native_fixture

    When call rebuild_with_unchanged_generated_files
    The status should be success
    The stdout should equal "$(printf 'miss\nhit')"
  End

  It 'rebuilds changed generated Rust and native libraries and restores them from cache'
    rust_toolchain_unavailable && Skip 'cargo and rustc are required'
    create_generated_native_fixture

    When call rebuild_with_changed_native_library
    The status should be success
    The stdout should equal "$(printf '9\n25\n223\nhit\n223')"
  End

  create_failing_build_script_fixture() {
    mkdir -p "$WORKSPACE/crates/failing/src"
    : > "$WORKSPACE/struo.star"
    cat >> "$WORKSPACE/struo.star" <<'STAR'

def crates_failing():
    rust_library(
        name = "failing",
        srcs = ["src/**/*.rs"],
        crate_name = "failing",
        crate_root = "src/lib.rs",
        build_script = "build.rs",
        edition = "2021",
    )

directory("crates/failing", crates_failing)
STAR
    printf 'pub fn value() -> i32 { 1 }\n' > "$WORKSPACE/crates/failing/src/lib.rs"
    cat > "$WORKSPACE/crates/failing/build.rs" <<'RS'
fn main() {
    println!("build script stdout is visible");
    eprintln!("build script stderr is visible");
    std::process::exit(7);
}
RS
  }

  It 'surfaces captured build script output when a declared action fails'
    create_failing_build_script_fixture

    When call struo build crates/failing/failing
    The status should be failure
    The stderr should include 'crates/failing/failing:build-script'
    The stderr should include 'stdout:'
    The stderr should include 'build script stdout is visible'
    The stderr should include 'build script stderr is visible'
    The stderr should not include 'last 16384 bytes of stderr'
  End

  It 'records evidence when a declared build action fails'
    create_failing_build_script_fixture
    struo build crates/failing/failing >/dev/null 2>&1 || true

    When call struo --format json query evidence crates/failing/failing:build
    The status should be success
    The stdout should include '"subject":{"kind":"target","id":"crates/failing/failing","verb":"build"}'
    The stdout should include '"status":"failed"'
    The stdout should include '"cache":"miss"'
    The stdout should include '"exit_code":7'
    The stdout should include '"stdout"'
    The stdout should include '"stderr"'
  End

  rebuild_embedded_source() {
    mkdir -p "$WORKSPACE/src"
    cat > "$WORKSPACE/struo.star" <<'STAR'
rust_library(name = "embedded", srcs = ["src/**"], crate_name = "embedded")

rust_binary(
    name = "app",
    srcs = ["main.rs"],
    deps = ["./embedded"],
    crate_root = "main.rs",
)
STAR
    cat > "$WORKSPACE/src/lib.rs" <<'RS'
pub fn message() -> &'static str { include_str!("message.txt") }
RS
    printf 'fn main() { print!("{}", embedded::message()); }\n' > "$WORKSPACE/main.rs"
    printf 'original payload\n' > "$WORKSPACE/src/message.txt"
    struo build app > "$WORKSPACE/first-build.log" 2>&1 || { cat "$WORKSPACE/first-build.log" >&2; return 1; }
    "$WORKSPACE/.struo/out/app/app" || return 1
    printf 'updated payload\n' > "$WORKSPACE/src/message.txt"
    struo build app > "$WORKSPACE/second-build.log" 2>&1 || { cat "$WORKSPACE/second-build.log" >&2; return 1; }
    "$WORKSPACE/.struo/out/app/app"
  }

  It 'rebuilds consumers when a non-Rust source embedded by a library changes'
    Skip if 'Rust toolchain is unavailable' rust_toolchain_unavailable

    When call rebuild_embedded_source
    The status should be success
    The line 1 of stdout should equal 'original payload'
    The line 2 of stdout should equal 'updated payload'
  End

  cargo_manifest_selection() {
    mkdir -p "$WORKSPACE/member/src" "$WORKSPACE/.cargo"
    cat > "$WORKSPACE/Cargo.toml" <<'TOML'
[package]
name = "root"
version.workspace = true

[lib]
path = "lib.rs"

[workspace]
members = ["member"]
resolver = "2"

[workspace.package]
version = "1.0.0"
TOML
    printf '[package]\nname = "member"\nversion.workspace = true\n' > "$WORKSPACE/member/Cargo.toml"
    printf '#[test]\nfn unit() {}\n' > "$WORKSPACE/member/src/lib.rs"
    printf '// See member/Cargo.toml for a separate package.\n#[test]\nfn unit() {}\n' > "$WORKSPACE/lib.rs"
    touch "$WORKSPACE/.cargo/config.toml" "$WORKSPACE/.cargo/notes.txt"
    for path in Cargo.toml Cargo.lock .cargo/config.toml member/Cargo.toml .cargo/notes.txt; do
      struo --format json query affected-tests --changed-path "$path" |
        jq -ec '[.[].id] | sort' || return
    done
    [ ! -e "$WORKSPACE/Cargo.lock" ] || return 1
    cargo generate-lockfile --offline --manifest-path "$WORKSPACE/Cargo.toml" >/dev/null 2>&1 || return
    cp "$WORKSPACE/Cargo.lock" "$SPEC_ROOT/native.lock"

    mkdir "$WORKSPACE/app"
    mv "$WORKSPACE/Cargo.toml" "$WORKSPACE/Cargo.lock" "$WORKSPACE/lib.rs" "$WORKSPACE/member" "$WORKSPACE/app/" || return
    cat > "$WORKSPACE/struo.star" <<'STAR'
cargo_workspace(
    name = "cargo",
    srcs = ["app/Cargo.toml"],
    manifest = "app/Cargo.toml",
)
STAR
    struo --format json query affected-tests --changed-path app/Cargo.lock |
      jq -ec '[.[].id] | sort' || return

    sed '/^\[workspace\]/,$d' "$WORKSPACE/app/Cargo.toml" > "$WORKSPACE/app/package.toml"
    mv "$WORKSPACE/app/package.toml" "$WORKSPACE/app/Cargo.toml"
    mv "$WORKSPACE/app/Cargo.lock" "$WORKSPACE/Cargo.lock" || return
    cat > "$WORKSPACE/Cargo.toml" <<'TOML'
[workspace]
members = ["app", "app/member"]
resolver = "2"

[workspace.package]
version = "1.0.0"
TOML
    cat > "$WORKSPACE/struo.star" <<'STAR'
workspace(projects = [])

rust_test(
    name = "independent",
    srcs = ["checks/smoke.rs"],
    crate_root = "checks/smoke.rs",
)
STAR
    mkdir -p "$WORKSPACE/checks"
    touch "$WORKSPACE/checks/smoke.rs"
    cat >> "$WORKSPACE/struo.star" <<'STAR'

def app():
    cargo_workspace(name = "cargo", srcs = ["Cargo.toml"])

directory("app", app)
STAR
    struo --format json query affected-tests --changed-path Cargo.toml |
      jq -ec '[.[].id] | sort' || return
    cp "$WORKSPACE/Cargo.lock" "$WORKSPACE/app/Cargo.lock"
    struo --format json query affected-tests --changed-path app/Cargo.lock |
      jq -ec '[.[].id] | sort' || return
    mkdir -p "$WORKSPACE/app/.cargo"
    touch "$WORKSPACE/app/.cargo/config.toml"
    struo --format json query affected-tests --changed-path app/.cargo/config.toml |
      jq -ec '[.[].id] | sort' || return
    add_arguments cargo 'lockfile = "lock.snapshot", resolver_inputs = ["Cargo.toml", ".cargo/*.toml", "*.snapshot"]'
    rm "$WORKSPACE/app/.cargo/config.toml"
    struo --format json query affected-tests --changed-path app/.cargo/config.toml |
      jq -ec '[.[].id] | sort' || return
    cp "$WORKSPACE/Cargo.lock" "$WORKSPACE/app/lock.snapshot"
    rm "$WORKSPACE/app/lock.snapshot"
    struo --format json query affected-tests --changed-path app/lock.snapshot |
      jq -ec '[.[].id] | sort' || return
    cat >> "$WORKSPACE/app/Cargo.toml" <<'TOML'

[dependencies]
member = { path = "member" }
TOML
    struo --format json query affected-tests --changed-path app/member/Cargo.toml |
      jq -ec '[.[].id] | sort' || return
    cmp "$SPEC_ROOT/native.lock" "$WORKSPACE/Cargo.lock"
  }

  cargo_nonmember_manifest_selection() {
    mkdir -p "$WORKSPACE/src" "$WORKSPACE/member/src" "$WORKSPACE/vendor/dep/src"
    cat > "$WORKSPACE/Cargo.toml" <<'TOML'
[package]
name = "app"
version = "1.0.0"
edition = "2021"

[workspace]
members = ["member"]
exclude = ["vendor"]
resolver = "2"

[dependencies]
dep = { path = "vendor/dep" }
TOML
    cat > "$WORKSPACE/vendor/Cargo.toml" <<'TOML'
[workspace]
members = ["dep"]

[workspace.package]
version = "1.0.0"
TOML
    printf '[package]\nname = "dep"\nversion.workspace = true\n' > "$WORKSPACE/vendor/dep/Cargo.toml"
    printf 'pub fn version() -> &'"'"'static str { env!("CARGO_PKG_VERSION") }\n' > "$WORKSPACE/vendor/dep/src/lib.rs"
    printf '#[test]\nfn version() { assert_eq!(dep::version(), "1.0.0"); }\n' > "$WORKSPACE/src/lib.rs"
    printf '[package]\nname = "member"\nversion = "1.0.0"\n' > "$WORKSPACE/member/Cargo.toml"
    printf '#[test]\nfn unit() {}\n' > "$WORKSPACE/member/src/lib.rs"
    for path in vendor/dep/Cargo.toml vendor/Cargo.toml member/Cargo.toml Cargo.toml; do
      struo --format json query affected-tests --changed-path "$path" |
        jq -ec '[.[].id] | sort' || return
    done
  }

  It 'retains nonmember dependency and inherited workspace manifests as shared inputs'
    Skip if 'Rust toolchain is unavailable' rust_toolchain_unavailable

    When call cargo_nonmember_manifest_selection
    The status should be success
    The line 1 of stdout should equal '["cargo_app_doc_tests","cargo_app_unit_tests","cargo_member_doc_tests","cargo_member_unit_tests"]'
    The line 2 of stdout should equal '["cargo_app_doc_tests","cargo_app_unit_tests","cargo_member_doc_tests","cargo_member_unit_tests"]'
    The line 3 of stdout should equal '["cargo_member_doc_tests","cargo_member_unit_tests"]'
    The line 4 of stdout should equal '["cargo_app_doc_tests","cargo_app_unit_tests","cargo_member_doc_tests","cargo_member_unit_tests"]'
  End

  It 'selects all Cargo members for workspace inputs but not for a member manifest'
    Skip if 'Rust toolchain is unavailable' rust_toolchain_unavailable

    When call cargo_manifest_selection
    The status should be success
    The line 1 of stdout should equal '["cargo_member_doc_tests","cargo_member_unit_tests","cargo_root_doc_tests","cargo_root_unit_tests"]'
    The line 2 of stdout should equal '["cargo_member_doc_tests","cargo_member_unit_tests","cargo_root_doc_tests","cargo_root_unit_tests"]'
    The line 3 of stdout should equal '["cargo_member_doc_tests","cargo_member_unit_tests","cargo_root_doc_tests","cargo_root_unit_tests"]'
    The line 4 of stdout should equal '["cargo_member_doc_tests","cargo_member_unit_tests"]'
    The line 5 of stdout should equal '["cargo_root_doc_tests","cargo_root_unit_tests"]'
    The line 6 of stdout should equal '["cargo_member_doc_tests","cargo_member_unit_tests","cargo_root_doc_tests","cargo_root_unit_tests"]'
    The line 7 of stdout should equal '["app/cargo_member_doc_tests","app/cargo_member_unit_tests","app/cargo_root_doc_tests","app/cargo_root_unit_tests"]'
    The line 8 of stdout should equal '["app/cargo_root_doc_tests","app/cargo_root_unit_tests"]'
    The line 9 of stdout should equal '["app/cargo_root_doc_tests","app/cargo_root_unit_tests"]'
    The line 10 of stdout should equal '["app/cargo_member_doc_tests","app/cargo_member_unit_tests","app/cargo_root_doc_tests","app/cargo_root_unit_tests"]'
    The line 11 of stdout should equal '["app/cargo_member_doc_tests","app/cargo_member_unit_tests","app/cargo_root_doc_tests","app/cargo_root_unit_tests"]'
    The line 12 of stdout should equal '["app/cargo_member_doc_tests","app/cargo_member_unit_tests","app/cargo_root_doc_tests","app/cargo_root_unit_tests"]'
  End
End
