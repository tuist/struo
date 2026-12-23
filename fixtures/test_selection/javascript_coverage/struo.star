jest_test(
    name = "JestTests",
    srcs = ["product.test.cjs"],
    batching = "target",
    coverage_per_test = True,
    coverage_sources = ["product.cjs", "unused.cjs"],
    data = ["product.cjs", "unused.cjs"],
)

vitest_test(
    name = "VitestTests",
    srcs = ["product.test.cjs"],
    args = ["--globals"],
    batching = "target",
    coverage_per_test = True,
    coverage_sources = ["product.cjs", "unused.cjs"],
    data = ["product.cjs", "unused.cjs"],
)
