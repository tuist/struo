#!/usr/bin/env bash
#MISE description="Run the tests optimized, with Cargo jobs capped to fit the memory available now"
set -euo pipefail

# Optimized test units hold up to about 4.3 GiB in rustc and most hold about
# 1.5 GiB, so a job budget of 2.5 GiB leaves room for one large unit at a time.
budget_kib=$((5 * 1024 * 1024 / 2))
case "$(uname -s)" in
  Linux)
    available_kib="$(awk '/^MemAvailable:/ { print $2 }' /proc/meminfo)"
    if [[ -r /sys/fs/cgroup/memory.max && "$(cat /sys/fs/cgroup/memory.max)" != max ]]; then
      cgroup_kib=$((($(cat /sys/fs/cgroup/memory.max) - $(cat /sys/fs/cgroup/memory.current)) / 1024))
      available_kib=$((cgroup_kib < available_kib ? cgroup_kib : available_kib))
    fi
    ;;
  Darwin) available_kib=$(($(sysctl -n hw.memsize) / 1024)) ;;
  *) available_kib="$budget_kib" ;;
esac
cpus="$(getconf _NPROCESSORS_ONLN)"
jobs=$((available_kib / budget_kib))
jobs=$((jobs < 1 ? 1 : jobs > cpus ? cpus : jobs))
echo "Building tests with $jobs jobs for $((available_kib / 1024)) MiB available" >&2

if [[ $# -eq 0 ]]; then
  set -- --workspace
fi
exec cargo test --locked --profile release-test --jobs "$jobs" "$@"
