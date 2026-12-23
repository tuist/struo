load("surface.star", "surface_action")

use_infrastructure(
    cache = {"provider": "benchmark"},
)

infrastructure(
    name = "benchmark",
    account = "benchmark",
    kind = "tuist",
    project = "benchmark-struo",
    url = "http://127.0.0.1:18081",
)

surface_action(
    name = "rust_cas",
    srcs = ["inputs/rust-cas.txt"],
    bytes = 8388608,
    delay_ms = 40,
    out = "rust-cas.bin",
)

surface_action(
    name = "rust_core",
    srcs = ["inputs/rust-core.txt"],
    deps = ["rust_cas"],
    bytes = 8388608,
    delay_ms = 40,
    out = "rust-core.bin",
)

surface_action(
    name = "rust_frontend",
    srcs = ["inputs/rust-frontend.txt"],
    bytes = 8388608,
    delay_ms = 40,
    out = "rust-frontend.bin",
)

surface_action(
    name = "rust_cli",
    srcs = ["inputs/rust-cli.txt"],
    deps = ["rust_cas", "rust_core", "rust_frontend"],
    bytes = 4194304,
    delay_ms = 40,
    out = "rust-cli.bin",
)

surface_action(
    name = "sdk_native",
    srcs = ["inputs/sdk-native.txt"],
    deps = ["rust_cas", "rust_core"],
    bytes = 8388608,
    delay_ms = 40,
    out = "sdk-native.bin",
)

surface_action(
    name = "sdk_javascript",
    srcs = ["inputs/sdk-javascript.txt"],
    deps = ["sdk_native"],
    bytes = 2097152,
    delay_ms = 40,
    out = "sdk-javascript.bin",
)

surface_action(
    name = "sdk_ruby",
    srcs = ["inputs/sdk-ruby.txt"],
    deps = ["sdk_native"],
    bytes = 2097152,
    delay_ms = 40,
    out = "sdk-ruby.bin",
)

surface_action(
    name = "docs_reference",
    srcs = ["inputs/docs-reference.txt"],
    deps = ["rust_cli"],
    bytes = 2097152,
    delay_ms = 40,
    out = "docs-reference.bin",
)

surface_action(
    name = "docs_site",
    srcs = ["inputs/docs-site.txt"],
    deps = ["docs_reference"],
    bytes = 4194304,
    delay_ms = 40,
    out = "docs-site.bin",
)

surface_action(
    name = "web_dependencies",
    srcs = ["inputs/web-dependencies.txt"],
    bytes = 16777216,
    delay_ms = 40,
    out = "web-dependencies.bin",
)

surface_action(
    name = "web_compile",
    srcs = ["inputs/web-compile.txt"],
    deps = ["web_dependencies"],
    bytes = 8388608,
    delay_ms = 40,
    out = "web-compile.bin",
)

surface_action(
    name = "web_assets",
    srcs = ["inputs/web-assets.txt"],
    deps = ["web_compile"],
    bytes = 4194304,
    delay_ms = 40,
    out = "web-assets.bin",
)

surface_action(
    name = "web_release",
    srcs = ["inputs/web-release.txt"],
    deps = ["web_assets", "web_compile"],
    bytes = 8388608,
    delay_ms = 40,
    out = "web-release.bin",
)

surface_action(
    name = "helm",
    srcs = ["inputs/helm.txt"],
    bytes = 1048576,
    delay_ms = 40,
    out = "helm.bin",
)

surface_action(
    name = "distribution",
    srcs = ["inputs/distribution.txt"],
    deps = ["docs_site", "helm", "rust_cli", "sdk_javascript", "sdk_ruby", "web_release"],
    bytes = 1048576,
    delay_ms = 40,
    out = "distribution.bin",
)
