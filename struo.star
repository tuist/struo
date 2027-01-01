# The web workflow opts into resolving Mix dependencies and running Elixir tests.
bool_flag(
    name = "website",
    build_setting_default = False,
)

# On in nightly runs and pull requests, which select tests from the coverage
# that `struo_cas_coverage_tests` records.
bool_flag(
    name = "test_coverage",
    build_setting_default = False,
)

use_infrastructure(
    cache = {"provider": "tuist"},
)

infrastructure(
    name = "tuist",
    account = "tuist",
    kind = "tuist",
    project = "struo",
)

infrastructure(
    name = "tuist-web",
    account = "tuist",
    kind = "tuist",
    project = "struo-web",
)

cargo_dependencies(
    name = "cargo_dependencies",
    srcs = [
        "Cargo.toml",
        "Cargo.lock",
        "crates/*/Cargo.toml",
        "third_party/libsqlite3-sys/Cargo.toml",
        "third_party/rust/src/metadata.json",
        "third_party/rust/src/host-metadata.json",
    ],
    # Most tests evaluate Starlark, which is about six times slower when the
    # interpreter is not optimized. Struo's own crates stay unoptimized, so an
    # edit still compiles quickly, and shared caches hold the dependencies.
    # Full dependency debug info also lands in every linked test binary.
    dep_rustc_flags = ["-C", "opt-level=3", "-C", "debuginfo=0"],
    host_metadata_file = "third_party/rust/src/host-metadata.json",
    lockfile = "Cargo.lock",
    manifest = "Cargo.toml",
    metadata_file = "third_party/rust/src/metadata.json",
    vendor_dir = "third_party/rust/vendor",
)

dockerfile_image(
    name = "web_image",
    dockerfile = "web/Dockerfile",
    tag = "struo-web:struo-dockerfile",
)

def crates_struo_cache_core():
    rust_library(
        name = "struo_cache_core",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-cache-core",
        crate_name = "struo_cache_core",
        crate_root = "src/lib.rs",
        edition = "2021",
    )

    rust_test(
        name = "struo_cache_core_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-cache-core",
        crate_name = "struo_cache_core",
        crate_root = "src/lib.rs",
        edition = "2021",
    )

directory("crates/struo-cache-core", crates_struo_cache_core)

def crates_struo_cas():
    # Tests
    rust_library(
        name = "struo_cas",
        srcs = ["src/**/*.rs"],
        deps = ["crates/struo-cache-core/struo_cache_core", "cargo_dependencies"],
        cargo_package = "struo-cas",
        crate_name = "struo_cas",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cas",
            "CARGO_PKG_NAME": "struo-cas",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    unit_tests = dict(
        srcs = ["src/**/*.rs"],
        deps = ["crates/struo-cache-core/struo_cache_core", "cargo_dependencies"],
        cargo_package = "struo-cas",
        crate_name = "struo_cas",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cas",
            "CARGO_PKG_NAME": "struo-cas",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_cas_unit_tests",
        target_compatible_with = ["test_coverage=false"],
        **unit_tests
    )

    # Measuring coverage starts a process for each test and never reuses a
    # cached result, so only the runs that use the coverage pay for it.
    rust_test(
        name = "struo_cas_coverage_tests",
        coverage_per_test = True,
        coverage_sources = [
            "src/blob.rs",
            "src/budget.rs",
            "src/chunks.rs",
            "src/error.rs",
            "src/filesystem.rs",
            "src/gc.rs",
            "src/integrity.rs",
            "src/provider.rs",
            "src/provider/producer.rs",
            "src/remote.rs",
            "src/remote/aws_credentials.rs",
            "src/remote/bundle.rs",
            "src/remote/http.rs",
            "src/remote/http/bazel.rs",
            "src/remote/local_only.rs",
            "src/remote/object_storage.rs",
            "src/remote/object_storage/client.rs",
            "src/remote/oidc.rs",
            "src/remote/sprites.rs",
            "src/remote/sprites/api.rs",
            "src/remote/sprites/bootstrap.rs",
            "src/remote/sprites/state.rs",
            "src/request_metadata.rs",
            "src/server.rs",
            "src/server/download.rs",
            "src/server/protocol.rs",
            "src/server/request.rs",
            "src/server/storage.rs",
            "src/stats.rs",
            "src/store.rs",
            "src/store/batch.rs",
            "src/store/copy.rs",
            "src/store/producer.rs",
            "src/store/staged.rs",
            "src/store/staging.rs",
            "src/store/stream.rs",
            "src/store/stream_encoder.rs",
            "src/store/stream_input.rs",
            "src/store/stream_producer.rs",
            "src/store/stream_window.rs",
            "src/store/stream_writer.rs",
            "src/transfer.rs",
            "src/tuist/auth.rs",
            "src/tuist/auth/classify.rs",
            "src/tuist/auth/cli_session.rs",
            "src/tuist/auth/device.rs",
            "src/tuist/auth/oauth.rs",
            "src/tuist/auth/oidc.rs",
            "src/tuist/auth/registration.rs",
            "src/tuist/cache.rs",
            "src/tuist/cache/batch_download.rs",
            "src/tuist/cache/batch_download/enqueue.rs",
            "src/tuist/cache/batch_download/mirror.rs",
            "src/tuist/cache/batch_download/rpc.rs",
            "src/tuist/cache/batch_rpc.rs",
            "src/tuist/cache/download.rs",
            "src/tuist/cache/endpoints.rs",
            "src/tuist/cache/execution.rs",
            "src/tuist/cache/stream_limits.rs",
            "src/tuist/cache_download.rs",
            "src/tuist/cache_download_body.rs",
            "src/tuist/file_body.rs",
            "src/tuist/flights.rs",
            "src/tuist/mod.rs",
            "src/tuist/projects.rs",
            "src/tuist/recovery.rs",
            "src/tuist/redact.rs",
            "src/tuist/retry.rs",
            "src/tuist/retry_hint.rs",
            "src/tuist/stall.rs",
            "src/tuist/status.rs",
        ],
        target_compatible_with = ["test_coverage=true"],
        **unit_tests
    )

    rust_test(
        name = "persistence_tests",
        srcs = ["tests/persistence.rs"],
        deps = ["crates/struo-cas/struo_cas", "cargo_dependencies"],
        cargo_package = "struo-cas",
        crate_name = "persistence",
        crate_root = "tests/persistence.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cas",
            "CARGO_PKG_NAME": "struo-cas",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-cas", crates_struo_cas)

def crates_struo_cli():
    docs = ["../../web/priv/docs/guide/**/*.md", "../../web/priv/docs/examples/**/*.md", "../../web/priv/docs/reference/**/*.md"]
    # Tests
    rust_library(
        name = "struo_cli",
        srcs = ["src/**/*.rs", "build.rs"],
        build_script = "build.rs",
        build_script_data = docs,
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "crates/struo-engine/struo_engine",
            "crates/struo-sandboxes/struo_sandboxes",
            "cargo_dependencies",
        ],
        cargo_package = "struo-cli",
        crate_name = "struo_cli",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cli",
            "CARGO_PKG_NAME": "struo-cli",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_binary(
        name = "struo",
        srcs = ["src/main.rs"],
        deps = ["crates/struo-cli/struo_cli", "cargo_dependencies"],
        cargo_package = "struo-cli",
        crate_name = "struo",
        crate_root = "src/main.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cli",
            "CARGO_PKG_NAME": "struo-cli",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_unit_tests",
        srcs = ["src/**/*.rs", "build.rs"],
        build_script = "build.rs",
        build_script_data = docs,
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "crates/struo-engine/struo_engine",
            "crates/struo-sandboxes/struo_sandboxes",
            "cargo_dependencies",
        ],
        cargo_package = "struo-cli",
        # A unit test compares this page with the server's catalog.
        compile_data = ["../../web/priv/docs/reference/mcp/tools.md"],
        crate_name = "struo_cli",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cli",
            "CARGO_PKG_NAME": "struo-cli",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "lint_tests",
        srcs = ["tests/lint.rs"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "crates/struo-engine/struo_engine",
            "crates/struo-sandboxes/struo_sandboxes",
            "cargo_dependencies",
        ],
        dependencies = {"bin_deps": ["crates/struo-cli/struo"]},
        cargo_package = "struo-cli",
        crate_name = "lint",
        crate_root = "tests/lint.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cli",
            "CARGO_PKG_NAME": "struo-cli",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    # The architecture tests read production sources at run time.
    rust_test(
        name = "test_architecture_tests",
        srcs = ["tests/test_architecture.rs"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "crates/struo-engine/struo_engine",
            "crates/struo-sandboxes/struo_sandboxes",
            "cargo_dependencies",
        ],
        cargo_package = "struo-cli",
        crate_name = "test_architecture",
        crate_root = "tests/test_architecture.rs",
        data = [
            "src/**/*.rs",
            "../struo-core/src/**/*.rs",
            "../struo-engine/src/**/*.rs",
            "../struo-events-client/src/**/*.rs",
            "../struo-frontend/src/**/*.rs",
            "../struo-sandboxes/src/**/*.rs",
            "../struo-session/src/**/*.rs",
        ],
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-cli",
            "CARGO_PKG_NAME": "struo-cli",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-cli", crates_struo_cli)

def crates_struo_foundation():
    # Tests
    rust_library(
        name = "struo_foundation",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cache-core/struo_cache_core",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-presentation/struo_presentation",
            "crates/struo-toolchain-guard/struo_toolchain_guard",
            "cargo_dependencies",
        ],
        cargo_package = "struo-foundation",
        crate_name = "struo_foundation",
        crate_root = "src/lib.rs",
        edition = "2021",
        features = ["default"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-foundation",
            "CARGO_PKG_NAME": "struo-foundation",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_foundation_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cache-core/struo_cache_core",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-presentation/struo_presentation",
            "crates/struo-toolchain-guard/struo_toolchain_guard",
            "cargo_dependencies",
        ],
        cargo_package = "struo-foundation",
        crate_name = "struo_foundation",
        crate_root = "src/lib.rs",
        edition = "2021",
        features = ["default"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-foundation",
            "CARGO_PKG_NAME": "struo-foundation",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-foundation", crates_struo_foundation)

def crates_struo_core():
    # Tests
    rust_library(
        name = "struo_core",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-presentation/struo_presentation",
            "crates/struo-cas/struo_cas",
            "crates/struo-foundation/struo_foundation",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-toolchain-guard/struo_toolchain_guard",
            "cargo_dependencies",
        ],
        cargo_package = "struo-core",
        crate_name = "struo_core",
        crate_root = "src/lib.rs",
        edition = "2021",
        features = ["default"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-core",
            "CARGO_PKG_NAME": "struo-core",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_core_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-presentation/struo_presentation",
            "crates/struo-cas/struo_cas",
            "crates/struo-foundation/struo_foundation",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-toolchain-guard/struo_toolchain_guard",
            "cargo_dependencies",
        ],
        cargo_package = "struo-core",
        crate_name = "struo_core",
        crate_root = "src/lib.rs",
        edition = "2021",
        features = ["default"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-core",
            "CARGO_PKG_NAME": "struo-core",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "runner_tests",
        srcs = ["tests/runner.rs"],
        deps = [
            "crates/struo-core/struo_core",
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "cargo_dependencies",
        ],
        cargo_package = "struo-core",
        crate_name = "runner",
        crate_root = "tests/runner.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-core",
            "CARGO_PKG_NAME": "struo-core",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-core", crates_struo_core)

def crates_struo_engine():
    # Tests
    rust_library(
        name = "struo_engine",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "cargo_dependencies",
        ],
        cargo_package = "struo-engine",
        crate_name = "struo_engine",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-engine",
            "CARGO_PKG_NAME": "struo-engine",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_engine_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "cargo_dependencies",
        ],
        cargo_package = "struo-engine",
        crate_name = "struo_engine",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-engine",
            "CARGO_PKG_NAME": "struo-engine",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-engine", crates_struo_engine)

def crates_struo_events_client():
    # Tests
    rust_library(
        name = "struo_events_client",
        srcs = ["src/**/*.rs", "proto/**/*.proto", "build.rs"],
        deps = ["crates/struo-foundation/struo_foundation", "cargo_dependencies"],
        build_script = "build.rs",
        cargo_package = "struo-events-client",
        crate_name = "struo_events_client",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-events-client",
            "CARGO_PKG_NAME": "struo-events-client",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_events_client_unit_tests",
        srcs = ["src/**/*.rs", "proto/**/*.proto", "build.rs"],
        deps = ["crates/struo-foundation/struo_foundation", "cargo_dependencies"],
        build_script = "build.rs",
        cargo_package = "struo-events-client",
        crate_name = "struo_events_client",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-events-client",
            "CARGO_PKG_NAME": "struo-events-client",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "end_to_end_tests",
        srcs = ["tests/end_to_end.rs"],
        deps = [
            "crates/struo-events-client/struo_events_client",
            "crates/struo-foundation/struo_foundation",
            "cargo_dependencies",
        ],
        cargo_package = "struo-events-client",
        crate_name = "end_to_end",
        crate_root = "tests/end_to_end.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-events-client",
            "CARGO_PKG_NAME": "struo-events-client",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-events-client", crates_struo_events_client)

def crates_struo_frontend():
    # Tests
    rust_library(
        name = "struo_frontend",
        srcs = ["src/**/*.rs", "prelude/**/*.star", "prelude/examples/**", "build.rs"],
        deps = [
            "crates/struo-presentation/struo_presentation",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-foundation/struo_foundation",
            "cargo_dependencies",
        ],
        build_script = "build.rs",
        cargo_package = "struo-frontend",
        crate_name = "struo_frontend",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-frontend",
            "CARGO_PKG_NAME": "struo-frontend",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_frontend_unit_tests",
        srcs = ["src/**/*.rs", "prelude/**/*.star", "prelude/examples/**", "build.rs"],
        deps = [
            "crates/struo-presentation/struo_presentation",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-foundation/struo_foundation",
            "cargo_dependencies",
        ],
        build_script = "build.rs",
        cargo_package = "struo-frontend",
        crate_name = "struo_frontend",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-frontend",
            "CARGO_PKG_NAME": "struo-frontend",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    # Native CMake discovery uses the host toolchains, not only declared fixtures.
    rust_test(
        name = "cmake_tests",
        srcs = ["tests/cmake.rs"],
        deps = [
            "crates/struo-frontend/struo_frontend",
            "crates/struo-host-tree/struo_host_tree",
            "cargo_dependencies",
        ],
        cacheable = False,
        cargo_package = "struo-frontend",
        crate_name = "cmake",
        crate_root = "tests/cmake.rs",
        edition = "2021",
        env_inherit = ["PATH", "HOME"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-frontend",
            "CARGO_PKG_NAME": "struo-frontend",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    # These tests load and build examples with the host toolchains on PATH,
    # which are not declared inputs, so their results are never replayed.
    rust_test(
        name = "examples_tests",
        srcs = ["tests/examples.rs", "../../fixtures/xcode_asset_symbols/**"],
        deps = [
            "crates/struo-frontend/struo_frontend",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-foundation/struo_foundation",
            "cargo_dependencies",
        ],
        dependencies = {"bin_deps": ["crates/struo-cli/struo"]},
        cacheable = False,
        cargo_package = "struo-frontend",
        crate_name = "examples",
        crate_root = "tests/examples.rs",
        edition = "2021",
        env_inherit = ["PATH", "HOME"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-frontend",
            "CARGO_PKG_NAME": "struo-frontend",
            "CARGO_PKG_VERSION": "0.0.0",
        },
        use_libtest_harness = False,
    )

    # These tests load and build examples with the host toolchains on PATH,
    # which are not declared inputs, so their results are never replayed.
    rust_test(
        name = "prelude_tests",
        srcs = [
            "tests/prelude.rs",
            "tests/prelude/**/*.rs",
            "prelude/**",
            "../../fixtures/gradle_locked/**",
            "../../fixtures/gradle_owned/**",
            "../../fixtures/native_graphs/mix/**",
            "../../fixtures/test_selection/**",
            "../../fixtures/xcode_alternate_app_icons/**",
            "../../fixtures/xcode_embed_only_frameworks/**",
            "../../fixtures/xcode_metal_shaders/**",
        ],
        deps = [
            "crates/struo-frontend/struo_frontend",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-foundation/struo_foundation",
            "cargo_dependencies",
        ],
        cacheable = False,
        cargo_package = "struo-frontend",
        crate_name = "prelude",
        crate_root = "tests/prelude.rs",
        edition = "2021",
        env_inherit = ["PATH", "HOME"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-frontend",
            "CARGO_PKG_NAME": "struo-frontend",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-frontend", crates_struo_frontend)

def crates_struo_host_tree():
    # Tests
    rust_library(
        name = "struo_host_tree",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-host-tree",
        crate_name = "struo_host_tree",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-host-tree",
            "CARGO_PKG_NAME": "struo-host-tree",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_host_tree_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-host-tree",
        crate_name = "struo_host_tree",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-host-tree",
            "CARGO_PKG_NAME": "struo-host-tree",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-host-tree", crates_struo_host_tree)

def crates_struo_presentation():
    rust_library(
        name = "struo_presentation",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-presentation",
        crate_name = "struo_presentation",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-presentation",
            "CARGO_PKG_NAME": "struo-presentation",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_presentation_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-presentation",
        crate_name = "struo_presentation",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-presentation",
            "CARGO_PKG_NAME": "struo-presentation",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-presentation", crates_struo_presentation)

def crates_struo_sandboxes():
    # Tests
    rust_library(
        name = "struo_sandboxes",
        srcs = ["src/**/*.rs", "src/**/*.py"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-core/struo_core",
            "cargo_dependencies",
        ],
        cargo_package = "struo-sandboxes",
        crate_name = "struo_sandboxes",
        crate_root = "src/lib.rs",
        edition = "2021",
        features = ["default", "remote-microsandbox"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-sandboxes",
            "CARGO_PKG_NAME": "struo-sandboxes",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_sandboxes_unit_tests",
        srcs = ["src/**/*.rs", "src/**/*.py"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-core/struo_core",
            "cargo_dependencies",
        ],
        cargo_package = "struo-sandboxes",
        crate_name = "struo_sandboxes",
        crate_root = "src/lib.rs",
        edition = "2021",
        features = ["default", "remote-microsandbox"],
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-sandboxes",
            "CARGO_PKG_NAME": "struo-sandboxes",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-sandboxes", crates_struo_sandboxes)

def crates_struo_session():
    # Tests
    rust_library(
        name = "struo_session",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "cargo_dependencies",
        ],
        cargo_package = "struo-session",
        crate_name = "struo_session",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-session",
            "CARGO_PKG_NAME": "struo-session",
            "CARGO_PKG_VERSION": "0.0.0",
            "STRUO_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_session_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cas/struo_cas",
            "crates/struo-core/struo_core",
            "crates/struo-events-client/struo_events_client",
            "crates/struo-frontend/struo_frontend",
            "cargo_dependencies",
        ],
        cargo_package = "struo-session",
        crate_name = "struo_session",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-session",
            "CARGO_PKG_NAME": "struo-session",
            "CARGO_PKG_VERSION": "0.0.0",
            "STRUO_VERSION": "0.0.0",
        },
    )

directory("crates/struo-session", crates_struo_session)

def crates_struo_toolchain_guard():
    rust_library(
        name = "struo_toolchain_guard",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-toolchain-guard",
        crate_name = "struo_toolchain_guard",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-toolchain-guard",
            "CARGO_PKG_NAME": "struo-toolchain-guard",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    # The executable Struo installs next to its own. Packaging names it
    # `struo-toolchain-guard`.
    # Tests
    rust_binary(
        name = "struo_toolchain_guard_bin",
        srcs = ["src/main.rs"],
        deps = ["crates/struo-toolchain-guard/struo_toolchain_guard", "cargo_dependencies"],
        cargo_package = "struo-toolchain-guard",
        crate_name = "struo_toolchain_guard",
        crate_root = "src/main.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-toolchain-guard",
            "CARGO_PKG_NAME": "struo-toolchain-guard",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_toolchain_guard_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        cargo_package = "struo-toolchain-guard",
        crate_name = "struo_toolchain_guard",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo-toolchain-guard",
            "CARGO_PKG_NAME": "struo-toolchain-guard",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo-toolchain-guard", crates_struo_toolchain_guard)

def crates_struo():
    # Tests
    rust_library(
        name = "struo",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cache-core/struo_cache_core",
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-foundation/struo_foundation",
            "crates/struo-sandboxes/struo_sandboxes",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "crates/struo-engine/struo_engine",
            "cargo_dependencies",
        ],
        cargo_package = "struo",
        crate_name = "struo",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo",
            "CARGO_PKG_NAME": "struo",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

    rust_test(
        name = "struo_unit_tests",
        srcs = ["src/**/*.rs"],
        deps = [
            "crates/struo-cache-core/struo_cache_core",
            "crates/struo-cas/struo_cas",
            "crates/struo-host-tree/struo_host_tree",
            "crates/struo-core/struo_core",
            "crates/struo-foundation/struo_foundation",
            "crates/struo-sandboxes/struo_sandboxes",
            "crates/struo-frontend/struo_frontend",
            "crates/struo-session/struo_session",
            "crates/struo-engine/struo_engine",
            "cargo_dependencies",
        ],
        cargo_package = "struo",
        crate_name = "struo",
        crate_root = "src/lib.rs",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "crates/struo",
            "CARGO_PKG_NAME": "struo",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("crates/struo", crates_struo)

def web():
    mix_dependencies(
        name = "dependencies_dev",
        target_compatible_with = ["website=true"],
        srcs = ["mix.exs", "mix.lock"],
        config = ["config/**/*.exs"],
        config_entry = "config/config.exs",
        lockfile = "mix.lock",
        manifest = "mix.exs",
        mix_env = "dev",
        resolver_inputs = ["mix.exs", "mix.lock", "deps/*/mix.exs", "deps/*/rebar.config"],
        target_prefix = "mix-dev",
        vendor_dir = "deps",
    )

    mix_dependencies(
        name = "dependencies_test",
        target_compatible_with = ["website=true"],
        srcs = ["mix.exs", "mix.lock"],
        config = ["config/**/*.exs"],
        config_entry = "config/config.exs",
        lockfile = "mix.lock",
        manifest = "mix.exs",
        mix_env = "test",
        resolver_inputs = ["mix.exs", "mix.lock", "deps/*/mix.exs", "deps/*/rebar.config"],
        target_prefix = "mix-test",
        vendor_dir = "deps",
    )

    mix_dependencies(
        name = "dependencies_prod",
        target_compatible_with = ["website=true"],
        srcs = ["mix.exs", "mix.lock"],
        config = ["config/**/*.exs"],
        config_entry = "config/config.exs",
        lockfile = "mix.lock",
        manifest = "mix.exs",
        mix_env = "prod",
        resolver_inputs = ["mix.exs", "mix.lock", "deps/*/mix.exs", "deps/*/rebar.config"],
        target_prefix = "mix-prod",
        vendor_dir = "deps",
    )

    mix_project(
        name = "application_dev",
        srcs = ["lib/**/*"],
        deps = ["./dependencies_dev"],
        app_name = "struo_site",
        compile_args = ["--warnings-as-errors"],
        config = ["config/**/*.exs"],
        data = [
            "assets/**/*",
            "priv/posts/**/*.md",
            "priv/changelog/**/*.md",
            "priv/docs/examples/**/*.md",
            "priv/docs/guide/**/*.md",
            "priv/docs/illustrations/*.svg",
            "priv/docs/reference/index.md",
            "priv/docs/reference/checks.md",
            "priv/docs/reference/manifest.md",
            "priv/docs/reference/cli/**/*.md",
            "priv/docs/reference/infrastructure/**/*.md",
            "priv/docs/reference/mcp/**/*.md",
            "priv/docs/reference/memory/**/*.md",
            "priv/docs/reference/modules/**/*.md",
            "priv/docs/reference/prelude/**/*.md",
            "priv/static/docs/icons/*.svg",
            "priv/static/docs/*.png",
            "priv/static/fonts/*",
            "priv/static/images/*.svg",
            "priv/static/images/*.webp",
            "priv/static/images/languages/*.svg",
        ],
        env_inherit = ["PORT"],
        manifest = "mix.exs",
        mix_env = "dev",
        priv = [
            "priv/posts/**/*.md",
            "priv/changelog/**/*.md",
            "priv/docs/examples/**/*.md",
            "priv/docs/guide/**/*.md",
            "priv/docs/illustrations/*.svg",
            "priv/docs/reference/index.md",
            "priv/docs/reference/checks.md",
            "priv/docs/reference/manifest.md",
            "priv/docs/reference/cli/**/*.md",
            "priv/docs/reference/infrastructure/**/*.md",
            "priv/docs/reference/mcp/**/*.md",
            "priv/docs/reference/memory/**/*.md",
            "priv/docs/reference/modules/**/*.md",
            "priv/docs/reference/prelude/**/*.md",
            "priv/static/docs/icons/*.svg",
            "priv/static/docs/*.png",
            "priv/static/favicon.ico",
            "priv/static/fonts/*",
            "priv/static/images/*.svg",
            "priv/static/images/*.webp",
            "priv/static/images/languages/*.svg",
            "priv/static/robots.txt",
        ],
        run_task = "phx.server",
    )

    mix_project(
        name = "application_test",
        srcs = ["lib/**/*", "test/support/**/*"],
        deps = ["./dependencies_test"],
        app_name = "struo_site",
        compile_args = ["--warnings-as-errors"],
        config = ["config/**/*.exs"],
        data = [
            ".formatter.exs",
            "mix.lock",
            "priv/posts/**/*.md",
            "priv/changelog/**/*.md",
            "priv/docs/examples/**/*.md",
            "priv/docs/guide/**/*.md",
            "priv/docs/illustrations/*.svg",
            "priv/docs/reference/index.md",
            "priv/docs/reference/checks.md",
            "priv/docs/reference/manifest.md",
            "priv/docs/reference/cli/**/*.md",
            "priv/docs/reference/infrastructure/**/*.md",
            "priv/docs/reference/mcp/**/*.md",
            "priv/docs/reference/memory/**/*.md",
            "priv/docs/reference/modules/**/*.md",
            "priv/docs/reference/prelude/**/*.md",
            "priv/static/docs/icons/*.svg",
            "priv/static/docs/*.png",
            "priv/static/fonts/*",
            "priv/static/images/*.svg",
            "priv/static/images/*.webp",
            "priv/static/images/languages/*.svg",
        ],
        manifest = "mix.exs",
        mix_env = "test",
        priv = [
            "priv/posts/**/*.md",
            "priv/changelog/**/*.md",
            "priv/docs/examples/**/*.md",
            "priv/docs/guide/**/*.md",
            "priv/docs/illustrations/*.svg",
            "priv/docs/reference/index.md",
            "priv/docs/reference/checks.md",
            "priv/docs/reference/manifest.md",
            "priv/docs/reference/cli/**/*.md",
            "priv/docs/reference/infrastructure/**/*.md",
            "priv/docs/reference/mcp/**/*.md",
            "priv/docs/reference/memory/**/*.md",
            "priv/docs/reference/modules/**/*.md",
            "priv/docs/reference/prelude/**/*.md",
            "priv/static/docs/icons/*.svg",
            "priv/static/docs/*.png",
            "priv/static/favicon.ico",
            "priv/static/fonts/*",
            "priv/static/images/*.svg",
            "priv/static/images/*.webp",
            "priv/static/images/languages/*.svg",
            "priv/static/robots.txt",
        ],
        run_cacheable = True,
        run_tasks = [["deps.unlock", "--check-unused"], ["format", "--check-formatted"], ["credo"]],
    )

    mix_release(
        name = "release",
        srcs = ["mix.exs"],
        deps = ["./application_prod"],
        config = ["config/**/*.exs"],
        data = [
            "assets/**/*",
            "deps/noora/priv/static/*",
            "deps/phoenix/package.json",
            "deps/phoenix/priv/static/*",
            "deps/phoenix_html/package.json",
            "deps/phoenix_html/priv/static/*",
            "deps/phoenix_live_view/package.json",
            "deps/phoenix_live_view/priv/static/*",
            "priv/posts/**/*.md",
            "priv/changelog/**/*.md",
            "priv/docs/examples/**/*.md",
            "priv/docs/guide/**/*.md",
            "priv/docs/illustrations/*.svg",
            "priv/docs/reference/index.md",
            "priv/docs/reference/checks.md",
            "priv/docs/reference/manifest.md",
            "priv/docs/reference/cli/**/*.md",
            "priv/docs/reference/infrastructure/**/*.md",
            "priv/docs/reference/mcp/**/*.md",
            "priv/docs/reference/memory/**/*.md",
            "priv/docs/reference/modules/**/*.md",
            "priv/docs/reference/prelude/**/*.md",
            "priv/static/docs/icons/*.svg",
            "priv/static/docs/*.json",
            "priv/static/docs/*.png",
            "priv/static/favicon.ico",
            "priv/static/fonts/*",
            "priv/static/images/*.svg",
            "priv/static/images/*.webp",
            "priv/static/images/languages/*.svg",
            "priv/static/robots.txt",
        ],
        manifest = "mix.exs",
        pre_tasks = [
            ["esbuild", "struo_site", "--minify"],
            ["esbuild", "docs", "--minify"],
            ["phx.digest", "--no-compile"],
        ],
        tools = ["_build/esbuild-*"],
    )

    elixir_test(
        name = "tests",
        srcs = ["test/**/*.exs"],
        deps = ["./application_test"],
        target_compatible_with = ["website=true"],
        cacheable = False,
        config = ["config/**/*.exs"],
    )

    mix_project(
        name = "application_prod",
        srcs = ["lib/**/*"],
        deps = ["./dependencies_prod"],
        app_name = "struo_site",
        compile_args = ["--warnings-as-errors"],
        config = ["config/config.exs", "config/prod.exs"],
        data = [
            "assets/**/*",
            "priv/posts/**/*.md",
            "priv/changelog/**/*.md",
            "priv/docs/examples/**/*.md",
            "priv/docs/guide/**/*.md",
            "priv/docs/illustrations/*.svg",
            "priv/docs/reference/index.md",
            "priv/docs/reference/checks.md",
            "priv/docs/reference/manifest.md",
            "priv/docs/reference/cli/**/*.md",
            "priv/docs/reference/infrastructure/**/*.md",
            "priv/docs/reference/mcp/**/*.md",
            "priv/docs/reference/memory/**/*.md",
            "priv/docs/reference/modules/**/*.md",
            "priv/docs/reference/prelude/**/*.md",
            "priv/static/docs/icons/*.svg",
            "priv/static/docs/*.png",
            "priv/static/fonts/*",
            "priv/static/images/*.svg",
            "priv/static/images/*.webp",
            "priv/static/images/languages/*.svg",
        ],
        manifest = "mix.exs",
        mix_env = "prod",
        priv = [
            "priv/posts/**/*.md",
            "priv/changelog/**/*.md",
            "priv/docs/examples/**/*.md",
            "priv/docs/guide/**/*.md",
            "priv/docs/illustrations/*.svg",
            "priv/docs/reference/index.md",
            "priv/docs/reference/checks.md",
            "priv/docs/reference/manifest.md",
            "priv/docs/reference/cli/**/*.md",
            "priv/docs/reference/infrastructure/**/*.md",
            "priv/docs/reference/mcp/**/*.md",
            "priv/docs/reference/memory/**/*.md",
            "priv/docs/reference/modules/**/*.md",
            "priv/docs/reference/prelude/**/*.md",
            "priv/static/docs/icons/*.svg",
            "priv/static/docs/*.png",
            "priv/static/favicon.ico",
            "priv/static/fonts/*",
            "priv/static/images/*.svg",
            "priv/static/images/*.webp",
            "priv/static/images/languages/*.svg",
            "priv/static/robots.txt",
        ],
    )

directory("web", web)

workspace(
    projects = [".", "crates/struo-frontend/prelude", "web"],
)
