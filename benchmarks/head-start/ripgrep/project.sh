# Head Start project: ripgrep, a line-oriented search tool written in Rust.
# Sourced by ../run.sh and ../warm-edit.sh; see ../AGENTS.md for each variable.

name_display=ripgrep
repository=https://github.com/BurntSushi/ripgrep
revision=af60c2de9d85e7f3d81c78601669468cf02dabab
root_target=cargo_ripgrep_bin_rg
edits="crates/core/main.rs crates/matcher/src/lib.rs"
manifests="Cargo.lock"

native_name=cargo
native_version="cargo --version"
native_fetch="cargo fetch --locked --quiet"
native_build="cargo build --locked --quiet --bin rg"
native_timeline_build="$native_build --timings"
native_timeline="node '$project/../helix/native-timeline.mjs' target/cargo-timings/cargo-timing.html"

isolate_env() {
  for var in $(env | sed -n 's/^\(CARGO_PROFILE_[^=]*\|CARGO_BUILD_[^=]*\|CARGO_TARGET_[^=]*\)=.*/\1/p'); do
    unset "$var"
  done
  unset CARGO_INCREMENTAL RUSTFLAGS RUSTDOCFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
}

setup_notes="Sets debug = 0 in the dev profile, which Struo applies only when a profile names it. Every tool builds the default dev profile without PCRE2."
setup() {
  printf '\n[profile.dev]\ndebug = 0\n' >>Cargo.toml
}

# A semantic edit: each round adds a black_box call at the top of a function
# body, so the edited function's code changes, not only its source text.
warm_edit_mutate() {
  local anchor
  case $1 in
    crates/core/main.rs) anchor='fn search_parallel(args: &HiArgs' ;;
    crates/matcher/src/lib.rs) anchor='pub fn new(start: usize, end: usize) -> Match {' ;;
    *) return 1 ;;
  esac
  A="$anchor" N="$2" awk '{ print } !done && index($0, ENVIRON["A"]) { print "        std::hint::black_box(" ENVIRON["N"] ");"; done = 1 }' "$1" >"$1.edit"
  grep -q "black_box($2);" "$1.edit" && mv "$1.edit" "$1"
}

# Runs the built rg inside the timer. A JIT tool compiles functions on first
# call, so its build alone is not comparable with an ahead-of-time build.
rg_artifact() {
  case $1 in
    native) printf 'target/debug/rg' ;;
    competitor) printf '.warm-edit/rg' ;;
    *) printf '.struo/out/%s/rg' "$root_target" ;;
  esac
}
# The search must reach both edited functions: --sort forces one thread, which
# skips search_parallel, so run two threads and sort the output afterwards.
warm_edit_exercise() {
  local rg out
  rg=$(rg_artifact "$1")
  "$rg" --version
  out=$("$rg" -j2 --count-matches 'fn [a-z_]+\(' crates) && LC_ALL=C sort <<<"$out"
}

# Blaze (https://github.com/indexable-inc/blaze) keeps its records in one store
# per machine under ~/.blaze. Everything there except its binaries, toolchain
# shelf and secret is build state, which the driver snapshots and empties.
# competitor_reset empties it and runs `blaze warm-toolchain`, so the cold state
# holds only the standard library's records, as Cargo and Struo start with a
# prebuilt standard library.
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
competitor_build() {
  blaze build --bin rg -o .warm-edit/rg
}
