#!/usr/bin/env bash
set -euo pipefail

if [[ ${1:-} != --inside ]]; then
  exec unshare --user --map-root-user --mount --propagation private bash "$0" --inside "$1"
fi

struo=$(realpath "$2")
state=$(mktemp -d)
trap 'umount "$state/work/parent/scratch" 2>/dev/null || :; rm -rf "$state"' EXIT
work=$state/work
export HOME=$state/home STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
export XDG_CACHE_HOME=$HOME/cache XDG_STATE_HOME=$HOME/state XDG_CONFIG_HOME=$HOME/config
mkdir -p "$HOME" "$work/parent/scratch" "$work/modules" "$state/outside"
printf 'keep\n' > "$state/outside/sentinel"
mount --bind "$state/outside" "$work/parent/scratch"
cat > "$work/struo.star" <<'STAR'
load("modules/fixture.star", "fixture")

fixture(name = "app")
STAR
cat > "$work/modules/fixture.star" <<'STAR'
def _impl(ctx):
    output = declare_output("result")
    run_action(
        argv = ["/bin/sh", "-c", "printf ran > \"$1\"", "sh", output],
        outputs = [output],
        clean_paths = ["parent"],
        cacheable = False,
    )
    return {}

fixture = target_kind(capabilities = [capability("build", ["default"])], impl = _impl)
STAR
if "$struo" -C "$work" --format json build app; then
  echo 'expected cleanup to reject the mounted child' >&2
  exit 1
fi
cat "$state/outside/sentinel"
