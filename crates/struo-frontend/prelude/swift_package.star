def _swift_package_workspace_impl(ctx):
    return {"label_id": ctx["label"]["id"], "swift_package_workspace": True, "targets": ctx["deps"]}

swift_package_workspace = target_kind(
    docs = "Native Swift package graph seed. Evaluates manifests without native version selection, reconciles native lock state in Starlark, and lowers settled products into existing Apple target kinds.",
    attrs = [
        attr("dependency_trust_identity", "string", default = "anonymous-v1", docs = "Nonsecret trust policy identity for retained dependency metadata observations.", configurable = False),
        attr("dependency_refresh_identity", "string", default = "initial", docs = "Explicit metadata observation generation. Change it to authorize observing changed dependency references.", configurable = False),
        attr("dependency_cache_only", "bool", default = "false", docs = "Require retained dependency reference observations and cached immutable sources without contacting their origins.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Instrument reachable native products and measure each complete test bundle as an atomic LLVM coverage unit.", configurable = False),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache module dependencies for package targets.", configurable = False),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared imports with explicit modules.", configurable = False, allowed_values = ["off", "error"]),
        attr("package_path", "string", default = ".", docs = "Package-relative directory containing Package.swift. Defaults to the native integration package.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to native integration resolution. Defaults to srcs when empty.", configurable = False),
        attr("platform", "string", default = "macos", docs = "Apple platform used when lowering the Swift package targets.", configurable = False),
        attr("minimum_os", "string", default = "13.0", docs = "Minimum Apple operating system version used when lowering package targets.", configurable = False),
        attr("sdk_variant", "string", default = "simulator", docs = "Simulator or device software development kit selection. Ignored for macOS.", configurable = False),
        attr("swift", "string", default = "swift", docs = "Swift executable used for resolution-disabled manifest evaluation. The default selects the executable paired with the resolved Swift compiler.", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Pin a specific Xcode developer directory for Swift and the Apple software development kit.", configurable = False),
        attr("package_name", "string", docs = "Package display name read from Package.swift during resolution. This value is resolver-generated and must not be set in a manifest.", configurable = False),
        attr("_display_name", "string", docs = "Resolver-owned display name for generic run reporting.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Resolver-owned first-party test target names used by targetless test selection.", configurable = False),
    ],
    resolver = _swift_package_workspace_resolver,
    deps = [dep("deps", ["apple_application", "apple_executable", "apple_linkable", "apple_test_bundle", "native_linkable", "swift_package_catalog"], "First-party Swift package products emitted by native integration discovery, including command-line tool executables lowered as `apple_executable`.")],
    providers = ["swift_package_workspace"], capabilities = [capability("build", [])],
    tools = [tool("swift", ["swift", "swiftc"])],
    examples = [example("swift-package-workspace-native-project", name = "Swift Package Manager native integration seed", use_when = "Use this when a Swift Package Manager workspace should derive first-party build and test targets from Package.swift.", platforms = ["macos"])],
    impl = _swift_package_workspace_impl,
)

swift_package = native_project(target_kind = "swift_package_workspace", docs = "Recognizes a native Swift Package Manager workspace from Package.swift.", markers = ["Package.swift"], target_name = "swift_package", inputs = ["Package.resolved", "Sources/**/*", "Tests/**/*", "Plugins/**/*", "Macros/**/*", "**/Package.swift", "**/Package@swift-*.swift", "**/Package.resolved"], exclude = _native_project_generated_dirs() + [".build", ".swiftpm", "Pods", "Carthage", "DerivedData", "node_modules"], input_exclude = [".build", ".git"], manifests = ["**/Package.swift", "**/Package.resolved", "**/Package@swift-*.swift"], on_match = "stop", requires_tools = ["swift", "swiftc"])
