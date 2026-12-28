#!/bin/bash
# Run only on the disposable after-work checkout left by continue.sh.
set -euo pipefail
project=$PWD/benchmarks/head-start/helix
source "$project/project.sh"
isolate_env
cd "$1"
root=$PWD
export XDG_CONFIG_HOME=$root/empty XDG_RUNTIME_DIR=$root/pair/after-runtime
export XDG_CACHE_HOME=$(cat scratch)/after XDG_STATE_HOME=$root/after-state
mkdir controls
cd after-work
git diff --exit-code -- crates/feature/src/lib.rs
v=0.7.0-ledr
for name in unchanged damaged recovered dependency revert; do
  case $name in
    damaged|recovered)
      if [[ $name == damaged ]]; then
        snapshot=$(find .struo -name root-inputs.v1 -type f)
        test -s "$snapshot"
        printf 'bad' >> "$snapshot"
      fi
      sed -i "s/^pub const VERSION:.*/pub const VERSION: \\&str = concat!(env!(\"CARGO_PKG_VERSION\"), \"-$name\");/" src/lib.rs
      v=0.7.0-$name;;
    dependency) printf '\npub const SKIP_SCHEDULER_CONTROL: u32 = 42;\n' >> crates/feature/src/lib.rs;;
    revert) git restore crates/feature/src/lib.rs;;
  esac
  dest=$root/controls/$name
  "$root/after" build cargo_laravel_rust --format json > "$dest.json"
  ar p .struo/out/cargo_laravel_rust/liblaravel-CARGO_LARAVEL_RUST.rlib lib.rmeta | strings | grep -Fx "$v" > "$dest.version"
  session=$(grep -l '"command":"build"' "$XDG_STATE_HOME"/struo/logs/*.log | sort | tail -1)
  cp "$session" "$dest.log"
  echo "$name"
  jq -c '.fields | select(.message=="completed cacheable declared graph action" or (.message | contains("root dependency snapshot")) or .message=="reused unchanged build receipt") | [.message,.identifier,.cache]' "$dest.log"
done
