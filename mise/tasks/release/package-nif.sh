#!/usr/bin/env bash
#MISE description="Build and package the Elixir package's native library for a target triple"
#USAGE flag "--target <target>" help="Rust target triple to compile"
#USAGE flag "--version <version>" help="Version number to embed in the library and asset name"
set -euo pipefail

release_tasks_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

target=""
version=""
while (($# > 0)); do
  case "$1" in
    --target)
      target="${2}"
      shift 2
      ;;
    --version)
      version="${2}"
      shift 2
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

# `built` is what the compiler writes. `asset` is what rustler_precompiled
# downloads, which names libraries as Erlang loads them: `.so` on macOS too, and
# without the `lib` prefix on Windows.
nif_version="2.15"
name="struo_nif-v${version}-nif-${nif_version}-${target}"
case "${target}" in
  *-apple-darwin)
    built="libstruo_nif.dylib"
    asset="lib${name}.so"
    ;;
  *-linux-gnu)
    built="libstruo_nif.so"
    asset="lib${name}.so"
    ;;
  *-windows-msvc)
    built="struo_nif.dll"
    asset="${name}.dll"
    ;;
  *)
    echo "--target must be a target the Elixir package supports: ${target}" >&2
    exit 1
    ;;
esac

if [[ ! "${version}" =~ ^[0-9]+[.][0-9]+[.][0-9]+([-+][0-9A-Za-z.-]+)?$ ]]; then
  echo "--version must be a semantic version" >&2
  exit 1
fi

stage_dir=""
cleanup() {
  "${release_tasks_dir}/write-rust-release-manifests.sh" --clear >/dev/null 2>&1 || true
  if [[ -n "${stage_dir}" ]]; then
    rm -rf "${stage_dir}"
  fi
}
trap cleanup EXIT

struo_bin="$("${release_tasks_dir}/bootstrap-struo.sh")"
"${release_tasks_dir}/prepare-rust-graph-deps.sh" --target "${target}" --nif
"${release_tasks_dir}/write-rust-release-manifests.sh" --target "${target}" --version "${version}" --nif

target_id="crates/struo-nif/struo_nif_nif_$(printf '%s' "${target}" | tr '.-' '__')"
"${struo_bin}" build "${target_id}" --format json --quiet
source=".struo/out/${target_id}/${built}"
if [[ ! -f "${source}" ]]; then
  echo "expected native library does not exist: ${source}" >&2
  exit 1
fi

# The package documents glibc 2.35 as its Linux floor, which the Ubuntu 22.04
# release runners provide; fail instead of silently raising it.
linux_glibc_ceiling="2.35"
case "${target}" in
  *-linux-gnu)
    required_glibc="$(objdump -T "${source}" | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/^GLIBC_//' | sort -uV | tail -n 1)"
    highest="$(printf '%s\n%s\n' "${required_glibc:-0}" "${linux_glibc_ceiling}" | sort -V | tail -n 1)"
    if [[ "${highest}" != "${linux_glibc_ceiling}" ]]; then
      echo "${source} requires glibc ${required_glibc}, above the ${linux_glibc_ceiling} release baseline; build it on an older userland" >&2
      exit 1
    fi
    ;;
esac

mkdir -p dist
stage_dir="$(mktemp -d)"
cp "${source}" "${stage_dir}/${asset}"
tar -C "${stage_dir}" -czf "dist/${asset}.tar.gz" "${asset}"
