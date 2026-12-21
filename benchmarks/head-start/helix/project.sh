# Head Start project: Helix, a terminal text editor written in Rust.
# Sourced by ../run.sh; see ../AGENTS.md for what each variable means.

name_display=Helix
repository=https://github.com/helix-editor/helix
revision=1a3fdfda6dfdda4567af6093a6249bb2bb422fc6
root_target=cargo_helix_term_bin_hx
edits="helix-term/src/health.rs helix-core/src/lib.rs"
manifests="Cargo.lock"

native_name=cargo
native_version="cargo --version"
native_fetch="cargo fetch --locked --quiet"
native_build="cargo build --locked --quiet -p helix-term --bin hx"
native_timeline_build="$native_build --timings"
native_timeline="node '$project/native-timeline.mjs' target/cargo-timings/cargo-timing.html"

# Settings from the caller's environment, such as CARGO_INCREMENTAL=0 or
# CARGO_PROFILE_DEV_DEBUG from a parent mise.toml, would change Cargo's build
# but not Struo's, which reads profiles from Cargo.toml.
isolate_env() {
  for var in $(env | sed -n 's/^\(CARGO_PROFILE_[^=]*\|CARGO_BUILD_[^=]*\|CARGO_TARGET_[^=]*\)=.*/\1/p'); do
    unset "$var"
  done
  unset CARGO_INCREMENTAL RUSTFLAGS RUSTDOCFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
}

setup_notes="Disables Helix's tree-sitter grammar download (HELIX_DISABLE_AUTO_GRAMMAR_BUILD) and sets debug = 0 in the dev profile, which Struo applies only when a profile names it. Both tools use the Rust toolchain mise selects for this repository."
setup() {
  printf '\n[env]\nHELIX_DISABLE_AUTO_GRAMMAR_BUILD = "1"\n' >>.cargo/config.toml
  printf '\n[profile.dev]\ndebug = 0\n' >>Cargo.toml
}

# Warm-edit hooks. The leaf edit changes the body of print_health, which the
# exercise runs. The core edit adds an unused public function to helix-core,
# changing its interface: crate-level tools rebuild dependents, while a tool
# that caches per item may compile nothing new.
warm_edit_mutate() {
  case $1 in
    helix-term/src/health.rs)
      A='pub fn print_health(health_arg: Option<String>) -> std::io::Result<()> {' N="$2" awk '{ print } !done && index($0, ENVIRON["A"]) { print "    std::hint::black_box(" ENVIRON["N"] ");"; done = 1 }' "$1" >"$1.edit"
      grep -q "black_box($2);" "$1.edit" && mv "$1.edit" "$1" ;;
    helix-core/src/lib.rs) printf '\npub fn warm_edit_%s() -> u32 {\n    %s\n}\n' "$2" "$2" >>"$1" ;;
    *) return 1 ;;
  esac
}

# Runs the built hx inside the timer, since a JIT tool compiles on first call.
warm_edit_exercise() {
  local hx
  case $1 in
    native) hx=target/debug/hx ;;
    competitor) hx=.warm-edit/hx ;;
    *) hx=".struo/out/$root_target/hx" ;;
  esac
  "$hx" --version
  "$hx" --health rust
}

# Blaze (https://github.com/indexable-inc/blaze) keeps one store per machine
# under ~/.blaze; see ../ripgrep/project.sh for how its state is isolated.
competitor_name=blaze
competitor_version="blaze version"
# Blaze reads BLAZE_HOME. The harness takes over this home's build state, so
# point it at a disposable machine or a dedicated home.
blaze_home="${BLAZE_HOME:-$HOME/.blaze}"
competitor_state=""
for blaze_dir in store v2 run runs cache c-cache profiles test build-script native-code-v1 native-work native-sysroot-v1 sources sdk-answers proc-macro warm-toolchain; do
  competitor_state+="$blaze_home/$blaze_dir "
done
# Blaze names its daemons after its resolved executable, such as
# blaze-0.20261202.1 on Linux, so match any blaze binary in the home.
blaze_daemon="^$blaze_home/bin/blaze[^ /]* "
# The change-journal daemon ignores SIGTERM. Stopping it before a restore keeps
# it from answering for a store it no longer matches, and from piling up.
competitor_stop() {
  pkill -KILL -f "${blaze_daemon}journal-helper" || true
  local i
  for i in 1 2 3 4 5 6 7 8 9 10; do
    pgrep -f "${blaze_daemon}journal-helper" >/dev/null || break
    sleep 0.2
  done
  ! pgrep -f "${blaze_daemon}journal-helper" >/dev/null || { echo 'blaze journal-helper survived SIGKILL' >&2; return 1; }
  rm -f "$blaze_home"/journal/*.sock
}
# After a command answers, Blaze may start `blaze gc --background`, which
# compacts and seals store segments. Archiving the store meanwhile yields a
# snapshot that names missing segments, and in live runs it would overlap the
# next tool's timed build, so wait for it outside the timer.
competitor_settle() {
  while pgrep -f "${blaze_daemon}gc --background" >/dev/null; do sleep 0.2; done
}
# Cold baseline: an empty store plus the standard library's records, as Cargo
# and Struo start with a prebuilt standard library.
competitor_reset() {
  competitor_settle
  competitor_stop
  for dir in $competitor_state; do
    mkdir -p "$dir"
    find "$dir" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
  done
  blaze warm-toolchain
}
# Blaze may not read Cargo's [env] table, so pass setup()'s variable directly.
# Cargo and Struo allow unsafe code, so let Blaze allow it too. Blaze
# 0.20261202.1 still fails to build Helix; see runs/2026-12-21-a7131caf-blaze-unsupported.
competitor_build() {
  HELIX_DISABLE_AUTO_GRAMMAR_BUILD=1 blaze build --allow-unsafe -p helix-term --bin hx -o .warm-edit/hx
}
