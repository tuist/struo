zig_test(
    name = "Tests",
    srcs = ["*.zig"],
    coverage_per_test = True,
    coverage_sources = ["product.zig", "unused.zig"],
    main = "tests.zig",
)
