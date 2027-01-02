#!/usr/bin/env bash
#MISE description="Inject or clear temporary Struo release graph targets"
#USAGE flag "--target <target>" help="Rust target triple to compile"
#USAGE flag "--version <version>" help="Version number to embed in final artifacts"
#USAGE flag "--bootstrap" help="Generate bootstrap targets that optimize dependencies but not Struo's own crates"
#USAGE flag "--nif" help="Generate targets for the Erlang library, which must unwind so a panic cannot stop its host"
#USAGE flag "--clear" help="Remove generated release targets"
set -euo pipefail

target=""
version="0.0.0"
clear=false
bootstrap=false
nif=false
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
    --clear)
      clear=true
      shift
      ;;
    --bootstrap)
      bootstrap=true
      shift
      ;;
    --nif)
      nif=true
      shift
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

remove_generated_block() {
  local tmp
  tmp="$(mktemp)"
  awk '
    /^# struo release generated targets start$/ { skip = 1; next }
    /^# struo release generated targets end$/ { skip = 0; next }
    skip != 1 { print }
  ' struo.star >"${tmp}"
  cat "${tmp}" >struo.star
  rm -f "${tmp}"
}

if [[ "${clear}" == true ]]; then
  remove_generated_block
  exit 0
fi

if [[ -z "${target}" ]]; then
  echo "--target is required" >&2
  exit 1
fi
if [[ ! "${target}" =~ ^[A-Za-z0-9_.-]+$ ]]; then
  echo "--target must be a Rust target triple" >&2
  exit 1
fi
if [[ ! "${version}" =~ ^[0-9]+[.][0-9]+[.][0-9]+([-+][0-9A-Za-z.-]+)?$ ]]; then
  echo "--version must be a semantic version" >&2
  exit 1
fi

suffix="$(printf '%s' "${target}" | tr '.-' '__')"

# The graph applies Cargo's dev profile, which defaults to full debug info.
# Release artifacts ship without it, as Cargo's release profile does;
# otherwise each Linux SDK library carries about 500 MB of DWARF and npm
# rejects the package.
case "${target}" in
  *-apple-ios*)
    release_flags='["-C", "opt-level=3", "-C", "codegen-units=1", "-C", "debuginfo=0"]'
    ;;
  *)
    release_flags='["-C", "opt-level=3", "-C", "codegen-units=1", "-C", "panic=abort", "-C", "debuginfo=0"]'
    ;;
esac
if [[ "${nif}" == true ]]; then
  suffix="nif_${suffix}"
  release_flags='["-C", "opt-level=3", "-C", "codegen-units=1", "-C", "debuginfo=0", "-C", "strip=symbols"]'
fi
dependency_flags="${release_flags}"
crate_flags="${release_flags}"
binary_options=''
if [[ "${target}" == *-windows-msvc && "${bootstrap}" == false ]]; then
  binary_options='msvc_pdb = True,
    rustc_flags = ["-C", "link-arg=/DEBUG:FULL", "-C", "link-arg=/OPT:REF,ICF", "-C", "link-arg=/INCREMENTAL:NO", "-C", "link-arg=/PDBALTPATH:%_PDB%"],'
fi

# The bootstrap Struo only drives graph builds, so its own crates skip
# optimization like the Cargo bootstrap profile, while dependencies such
# as the Starlark interpreter and hashers stay optimized.
if [[ "${bootstrap}" == true ]]; then
  suffix="bootstrap_${suffix}"
  dependency_flags='["-C", "opt-level=3"]'
  crate_flags='[]'
fi
dependency_target="cargo_dependencies_${suffix}"

remove_generated_block

cat >>struo.star <<EOF
# struo release generated targets start
cargo_dependencies(
    name = "${dependency_target}",
    srcs = [
        "Cargo.toml",
        "Cargo.lock",
        "crates/*/Cargo.toml",
        "third_party/libsqlite3-sys/Cargo.toml",
        "third_party/rust/src/formulas/**",
    ],
    manifest = "Cargo.toml",
    lockfile = "Cargo.lock",
    vendor_dir = "third_party/rust/vendor",
    metadata_file = "third_party/rust/src/metadata-${target}.json",
    host_metadata_file = "third_party/rust/src/host-metadata-${target}.json",
    resolver_inputs = [
        "Cargo.toml",
        "Cargo.lock",
        "crates/*/Cargo.toml",
        "third_party/libsqlite3-sys/Cargo.toml",
        "third_party/rust/src/metadata-${target}.json",
        "third_party/rust/src/host-metadata-${target}.json",
    ],
    target = "${target}",
    dep_rustc_flags = ${dependency_flags},
)

def release_target(kind, name, crate_name, deps = [], srcs = ["src/**/*.rs"], crate_root = "src/lib.rs", rustc_env = {}, rustc_flags = [], **attrs):
    package = package_name().split("/")[-1]
    env = {
        "CARGO_MANIFEST_DIR": package_name(),
        "CARGO_PKG_NAME": package,
        "CARGO_PKG_VERSION": "${version}",
    }
    env.update(rustc_env)
    kind(
        name = name + "_${suffix}",
        srcs = srcs,
        deps = ["crates/" + dep + "_${suffix}" for dep in deps] + ["${dependency_target}"],
        crate_name = crate_name,
        crate_root = crate_root,
        edition = "2021",
        target = "${target}",
        rustc_flags = ${crate_flags} + rustc_flags,
        cargo_package = package,
        rustc_env = env,
        **attrs
    )

directory("crates/struo-cache-core", release_target, rust_library, "struo_cache_core", "struo_cache_core")

directory(
    "crates/struo-cas",
    release_target,
    rust_library,
    "struo_cas",
    "struo_cas",
    deps = ["struo-cache-core/struo_cache_core"],
)

directory("crates/struo-host-tree", release_target, rust_library, "struo_host_tree", "struo_host_tree")

directory("crates/struo-toolchain-guard", release_target, rust_library, "struo_toolchain_guard", "struo_toolchain_guard")

directory(
    "crates/struo-toolchain-guard",
    release_target,
    rust_binary,
    "struo_toolchain_guard_bin",
    "struo_toolchain_guard",
    deps = ["struo-toolchain-guard/struo_toolchain_guard"],
    srcs = ["src/main.rs"],
    crate_root = "src/main.rs",
    ${binary_options}
)

directory("crates/struo-presentation", release_target, rust_library, "struo_presentation", "struo_presentation")

directory(
    "crates/struo-foundation",
    release_target,
    rust_library,
    "struo_foundation",
    "struo_foundation",
    deps = [
        "struo-cache-core/struo_cache_core",
        "struo-host-tree/struo_host_tree",
        "struo-presentation/struo_presentation",
        "struo-toolchain-guard/struo_toolchain_guard",
    ],
)

directory(
    "crates/struo-core",
    release_target,
    rust_library,
    "struo_core",
    "struo_core",
    deps = [
        "struo-presentation/struo_presentation",
        "struo-cas/struo_cas",
        "struo-foundation/struo_foundation",
        "struo-host-tree/struo_host_tree",
        "struo-toolchain-guard/struo_toolchain_guard",
    ],
)

directory(
    "crates/struo-sandboxes",
    release_target,
    rust_library,
    "struo_sandboxes",
    "struo_sandboxes",
    deps = [
        "struo-cas/struo_cas",
        "struo-core/struo_core",
    ],
    srcs = ["src/**/*.rs", "src/**/*.py"],
    features = ["default", "remote-microsandbox"],
)

directory(
    "crates/struo-events-client",
    release_target,
    rust_library,
    "struo_events_client",
    "struo_events_client",
    deps = ["struo-foundation/struo_foundation"],
    srcs = ["src/**/*.rs", "proto/**/*.proto", "build.rs"],
    build_script = "build.rs",
)

directory(
    "crates/struo-frontend",
    release_target,
    rust_library,
    "struo_frontend",
    "struo_frontend",
    deps = [
        "struo-presentation/struo_presentation",
        "struo-host-tree/struo_host_tree",
        "struo-foundation/struo_foundation",
    ],
    srcs = ["src/**/*.rs", "prelude/**/*.star", "prelude/examples/**", "build.rs"],
    build_script = "build.rs",
)

def release_sdk():
    for crate_type in ["cdylib", "staticlib", "rlib"]:
        release_target(
            rust_library,
            "struo_" + crate_type,
            "struo",
            deps = [
                "struo-cache-core/struo_cache_core",
                "struo-cas/struo_cas",
                "struo-host-tree/struo_host_tree",
                "struo-core/struo_core",
                "struo-foundation/struo_foundation",
                "struo-frontend/struo_frontend",
                "struo-session/struo_session",
                "struo-engine/struo_engine",
                "struo-sandboxes/struo_sandboxes",
            ],
            srcs = ["src/**/*.rs", "include/**/*", "swift/**/*.swift"],
            crate_type = crate_type,
            # The npm package carries one shared library per platform, and npm
            # rejects oversized packages. Exported symbols survive stripping.
            rustc_flags = ["-C", "strip=symbols"] if crate_type == "cdylib" else [],
        )

directory("crates/struo", release_sdk)

directory(
    "crates/struo-nif",
    release_target,
    rust_library,
    "struo_nif",
    "struo_nif",
    deps = [
        "struo-core/struo_core",
        "struo/struo_rlib",
    ],
    srcs = ["src/**/*.rs", "build.rs"],
    build_script = "build.rs",
    crate_type = "cdylib",
    # Rustler names the library's entry point from these, which Cargo sets.
    rustc_env = {"CARGO_CRATE_NAME": "struo_nif", "CARGO_PRIMARY_PACKAGE": "1"},
)

directory(
    "crates/struo-session",
    release_target,
    rust_library,
    "struo_session",
    "struo_session",
    deps = [
        "struo-cas/struo_cas",
        "struo-core/struo_core",
        "struo-events-client/struo_events_client",
        "struo-frontend/struo_frontend",
    ],
    rustc_env = {"CARGO_PKG_VERSION": "0.0.0", "STRUO_VERSION": "${version}"},
)

directory(
    "crates/struo-engine",
    release_target,
    rust_library,
    "struo_engine",
    "struo_engine",
    deps = [
        "struo-cas/struo_cas",
        "struo-host-tree/struo_host_tree",
        "struo-core/struo_core",
        "struo-events-client/struo_events_client",
        "struo-frontend/struo_frontend",
        "struo-session/struo_session",
    ],
    rustc_env = {"CARGO_PKG_VERSION": "0.0.0"},
)

directory(
    "crates/struo-cli",
    release_target,
    rust_library,
    "struo_cli_lib",
    "struo_cli",
    srcs = ["src/**/*.rs", "build.rs"],
    build_script = "build.rs",
    build_script_data = ["../../web/priv/docs/guide/**/*.md", "../../web/priv/docs/examples/**/*.md", "../../web/priv/docs/reference/**/*.md"],
    deps = [
        "struo-cas/struo_cas",
        "struo-host-tree/struo_host_tree",
        "struo-core/struo_core",
        "struo-events-client/struo_events_client",
        "struo-frontend/struo_frontend",
        "struo-session/struo_session",
        "struo-engine/struo_engine",
        "struo-sandboxes/struo_sandboxes",
    ],
    rustc_env = {"CARGO_PKG_VERSION": "0.0.0"},
)

directory(
    "crates/struo-cli",
    release_target,
    rust_binary,
    "struo_cli",
    "struo",
    deps = ["struo-cli/struo_cli_lib"],
    srcs = ["src/main.rs"],
    crate_root = "src/main.rs",
    rustc_env = {"CARGO_PKG_VERSION": "0.0.0"},
    ${binary_options}
)
# struo release generated targets end
EOF
