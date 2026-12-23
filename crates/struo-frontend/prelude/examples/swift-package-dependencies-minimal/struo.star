swift_package_dependencies(
    name = "Packages",
    srcs = [
        "Package.swift",
        "Package.resolved",
        "swiftpm-dependencies.json",
        "Sources/**/*.swift",
        "Vendor/Greeting/**/*.swift",
        "Vendor/Greeting/Package.swift",
    ],
    graph_file = "swiftpm-dependencies.json",
    minimum_os = "13.0",
    package_path = ".",
    platform = "macos",
    products = ["Root", "Greeting"],
    resolved_file = "Package.resolved",
    resolver_inputs = [
        "Package.swift",
        "Package.resolved",
        "swiftpm-dependencies.json",
        "Vendor/Greeting/Package.swift",
    ],
)

apple_application(
    name = "Consumer",
    srcs = ["Consumer/**/*.swift"],
    deps = ["./Packages"],
    bundle_id = "dev.struo.Consumer",
    minimum_os = "13.0",
    platform = "macos",
)
