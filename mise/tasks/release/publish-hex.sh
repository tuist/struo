#!/usr/bin/env bash
#MISE description="Publish the Elixir package to Hex"
#USAGE flag "--version <version>" help="Version being released, which has a GitHub release"
#USAGE flag "--libraries <libraries>" help="Directory of packaged native libraries to add to the GitHub release first"
#USAGE flag "--dry-run" help="Build and check the package without publishing it"
set -euo pipefail

version=""
libraries=""
dry_run=false
while (($# > 0)); do
  case "$1" in
    --version)
      version="${2}"
      shift 2
      ;;
    --libraries)
      libraries="${2}"
      shift 2
      ;;
    --dry-run)
      dry_run=true
      shift
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

if [[ ! "${version}" =~ ^[0-9]+[.][0-9]+[.][0-9]+([-+][0-9A-Za-z.+-]+)?$ ]]; then
  echo "--version must be a semantic version" >&2
  exit 1
fi

release_status() {
  curl -sS --max-time 15 -o /dev/null -w '%{http_code}' "https://hex.pm/api/packages/struo/releases/${version}"
}

if [[ "${dry_run}" == false ]]; then
  status="$(release_status)"
  if [[ "${status}" == 200 ]]; then
    echo "struo ${version} is already on Hex; skipping"
    exit 0
  fi
  if [[ "${status}" != 404 ]]; then
    echo "Cannot check struo ${version} on Hex (HTTP ${status}); leaving libraries untouched" >&2
    exit 1
  fi
  # A published package accepts only the libraries it was built with, so this
  # may replace them until the package is on Hex, and not after.
  if [[ -n "${libraries}" ]]; then
    gh release upload "${version}" "${libraries}"/*struo_nif-*.tar.gz --clobber
  fi
fi

stage_dir="$(mktemp -d)"
trap 'rm -rf "${stage_dir}"' EXIT
cp -R packages/elixir "${stage_dir}/package"
cd "${stage_dir}/package"
rm -rf _build deps checksum-*.exs

sed "s/@version \"0.0.0\"/@version \"${version}\"/" mix.exs > mix.exs.stamped
mv mix.exs.stamped mix.exs
if ! grep -qF "@version \"${version}\"" mix.exs; then
  echo "packages/elixir/mix.exs no longer holds the version this script replaces" >&2
  exit 1
fi

# The package must use the published library, not one from a checkout.
unset STRUO_NIF_PATH
mix local.hex --force --if-missing
mix deps.get
# Hashes every published library into the package, so a user's build rejects one
# that was replaced after the release. Compiling fails until the hashes exist, but
# first records which libraries to hash, which --no-config reads.
mix deps.compile
mix compile >/dev/null 2>&1 || true
mix rustler_precompiled.download Struo.Native --all --no-config

# Install what users will get, and call into its library.
mix hex.build --unpack --output "${stage_dir}/installed"
(
  cd "${stage_dir}/installed"
  mix deps.get
  mix run -e '64 = String.length(Struo.digest("struo"))'
)

if [[ "${dry_run}" == true ]]; then
  exit 0
fi
mix hex.publish --yes

# Mix also exits successfully when Hex holds the release for approval.
for delay in 0 5 10 20 30; do
  sleep "${delay}"
  if [[ "$(release_status)" == 200 ]]; then
    echo "Published https://hex.pm/packages/struo/${version}"
    exit 0
  fi
done
echo "::error::Could not verify struo ${version} on public Hex. Check https://hex.pm/dashboard/staged-releases/hexpm/struo/${version} before retrying." >&2
exit 1
