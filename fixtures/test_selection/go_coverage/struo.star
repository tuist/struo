go_library(
    name = "Shared",
    srcs = ["shared/*.go"],
    package = "./shared",
)

go_test(
    name = "AlphaTests",
    srcs = ["alpha/*.go"],
    deps = ["Shared"],
    cover_packages = ["example.com/coverage-selection/shared"],
    coverage_per_test = True,
    package = "./alpha",
)

go_test(
    name = "BetaTests",
    srcs = ["beta/*.go"],
    deps = ["Shared"],
    cover_packages = ["example.com/coverage-selection/shared"],
    coverage_per_test = True,
    package = "./beta",
)

go_test(
    name = "NarrowTests",
    srcs = ["narrow/*.go"],
    deps = ["Shared"],
    cover_packages = ["example.com/coverage-selection/narrow"],
    coverage_per_test = True,
    package = "./narrow",
)
