#!/usr/bin/env bash
#MISE description="Build and package a release archive for a target triple"
#USAGE flag "--target <target>" help="Rust target triple to compile"
#USAGE flag "--version <version>" help="Version number to embed in the binary and asset name"
#USAGE flag "--worker-guard <path>" var=#true help="A worker's toolchain guard, named struo-toolchain-guard-<target>, to ship in the archive"
set -euo pipefail

release_tasks_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

target=""
version=""
worker_guards=()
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
    --worker-guard)
      worker_guards+=("${2}")
      shift 2
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

if [[ -z "${target}" || -z "${version}" ]]; then
  echo "--target and --version are required" >&2
  exit 1
fi

# Remote executors run actions that use a toolchain under the guard built for
# the worker's target, and look for it next to struo by that target's name.
worker_guard_names=()
for worker_guard in "${worker_guards[@]+"${worker_guards[@]}"}"; do
  name="$(basename "${worker_guard}")"
  if [[ ! "${name}" =~ ^struo-toolchain-guard-[A-Za-z0-9_.-]+$ || ! -f "${worker_guard}" ]]; then
    echo "--worker-guard must name a file called struo-toolchain-guard-<target>: ${worker_guard}" >&2
    exit 1
  fi
  worker_guard_names+=("${name}")
done

if [[ ! "${version}" =~ ^[0-9]+[.][0-9]+[.][0-9]+([-+][0-9A-Za-z.-]+)?$ ]]; then
  echo "--version must be a semantic version" >&2
  exit 1
fi

target_suffix() {
  printf '%s' "$1" | tr '.-' '__'
}

stage_dir=""
cleanup() {
  "${release_tasks_dir}/write-rust-release-manifests.sh" --clear >/dev/null 2>&1 || true
  if [[ -n "${stage_dir}" ]]; then
    rm -rf "${stage_dir}"
  fi
}
trap cleanup EXIT

mkdir -p dist
struo_bin="$("${release_tasks_dir}/bootstrap-struo.sh")"
"${release_tasks_dir}/prepare-rust-graph-deps.sh" --target "${target}"
"${release_tasks_dir}/write-rust-release-manifests.sh" --target "${target}" --version "${version}"

# Windows uses the .exe suffix; everything else ships a bare binary.
case "${target}" in
  *-windows-*)
    exe=".exe"
    ;;
  *)
    exe=""
    ;;
esac
bin_name="struo${exe}"
# The executor runs actions that use a toolchain under this helper, and
# looks for it next to the struo executable.
guard_name="struo-toolchain-guard${exe}"

suffix="$(target_suffix "${target}")"
target_id="crates/struo-cli/struo_cli_${suffix}"
guard_target_id="crates/struo-toolchain-guard/struo_toolchain_guard_bin_${suffix}"
"${struo_bin}" build "${target_id}" --format json --quiet
"${struo_bin}" build "${guard_target_id}" --format json --quiet
source=".struo/out/${target_id}/${bin_name}"
guard_source=".struo/out/${guard_target_id}/struo_toolchain_guard${exe}"
for built in "${source}" "${guard_source}"; do
  if [[ ! -f "${built}" ]]; then
    echo "expected binary does not exist: ${built}" >&2
    exit 1
  fi
done

# Linux binaries take their glibc symbol versions from the build host's
# headers. The release runners use Ubuntu 22.04 so the binary loads on
# glibc 2.35 userlands; fail instead of silently raising that floor.
linux_glibc_ceiling="2.35"
case "${target}" in
  *-linux-gnu)
    for built in "${source}" "${guard_source}"; do
      required_glibc="$(objdump -T "${built}" | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/^GLIBC_//' | sort -uV | tail -n 1)"
      highest="$(printf '%s\n%s\n' "${required_glibc:-0}" "${linux_glibc_ceiling}" | sort -V | tail -n 1)"
      if [[ "${highest}" != "${linux_glibc_ceiling}" ]]; then
        echo "${built} requires glibc ${required_glibc}, above the ${linux_glibc_ceiling} release baseline; build it on an older userland" >&2
        exit 1
      fi
    done
    ;;
esac

stage_dir="$(mktemp -d)"
cp "${source}" "${stage_dir}/${bin_name}"
cp "${guard_source}" "${stage_dir}/${guard_name}"
mkdir "${stage_dir}/symbols"
for name in "${bin_name}" "${guard_name}"; do
  binary="${stage_dir}/${name}"
  symbols="${stage_dir}/symbols/${name}"
  case "${target}" in
    *-linux-gnu)
      objcopy --only-keep-debug "${binary}" "${symbols}.debug"
      strip --strip-all "${binary}"
      objcopy --add-gnu-debuglink="${symbols}.debug" "${binary}"
      ;;
    *-apple-darwin)
      # With no DWARF, atos needs the original Mach-O symbol table.
      cp "${binary}" "${symbols}"
      strip -x "${binary}"
      codesign --force --sign - "${binary}"
      ;;
    *-windows-msvc)
      built="${source}"
      if [[ "${name}" == "${guard_name}" ]]; then
        built="${guard_source}"
      fi
      cp "${built%.exe}.pdb" "${stage_dir}/symbols/"
      ;;
    *) echo "unsupported release target: ${target}" >&2; exit 1 ;;
  esac
done
for worker_guard in "${worker_guards[@]+"${worker_guards[@]}"}"; do
  cp "${worker_guard}" "${stage_dir}/"
  chmod +x "${stage_dir}/$(basename "${worker_guard}")"
done

# tar.gz everywhere, modern Windows ships tar(1) and `mise install`'s
# ubi backend handles either format. Keeping one extension across
# platforms makes the asset-naming pattern downstream tools key off
# (mise/aqua/ubi) trivially predictable.
asset="struo-${version}-${target}.tar.gz"
tar -C "${stage_dir}" -czf "dist/${asset}" "${bin_name}" "${guard_name}" "${worker_guard_names[@]+"${worker_guard_names[@]}"}"
symbols_asset="struo-symbols-${version}-${target}.tgz"
tar -C "${stage_dir}" -czf "dist/${symbols_asset}" symbols

# sha256: sha256sum on Linux and Git-Bash-on-Windows; shasum -a 256 on macOS.
for file in "${asset}" "${symbols_asset}"; do
  if command -v sha256sum >/dev/null 2>&1; then
    (cd dist && sha256sum "${file}" > "${file}.sha256")
  else
    (cd dist && shasum -a 256 "${file}" > "${file}.sha256")
  fi
done
