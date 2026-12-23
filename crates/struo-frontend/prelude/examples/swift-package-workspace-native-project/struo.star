swift_package_workspace(
    name = "swift_package",
    srcs = ["Package.swift", "Sources/**/*.swift", "Tests/**/*.swift"],
    resolver_inputs = ["Package.swift", "Sources/**/*.swift", "Tests/**/*.swift"],
)
