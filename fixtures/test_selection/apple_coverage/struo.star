apple_library(
    name = "Product",
    srcs = ["Product/*.swift"],
    minimum_os = "14.0",
    platform = "macos",
    swift_flags = ["-profile-generate", "-profile-coverage-mapping"],
)

apple_test_bundle(
    name = "SwiftTests",
    srcs = ["SwiftTests.swift"],
    deps = ["Product"],
    coverage_per_test = True,
    coverage_sources = ["Product/*.swift"],
    minimum_os = "14.0",
    platform = "macos",
    swift_testing = True,
)

apple_test_bundle(
    name = "XCTestTests",
    srcs = ["XCTestTests.swift"],
    deps = ["Product"],
    coverage_per_test = True,
    coverage_sources = ["Product/*.swift"],
    minimum_os = "14.0",
    platform = "macos",
)
