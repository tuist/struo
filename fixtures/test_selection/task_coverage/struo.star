nx_test(
    name = "NxTests",
    srcs = ["packages/native/**/*"],
    command_cwd = "packages/native",
    commands = ["jest"],
    coverage_per_test = True,
    coverage_sources = ["packages/native/product.cjs", "packages/native/unused.cjs"],
    project = "native",
    runnable = True,
    task = "test",
)

turbo_test(
    name = "TurboTests",
    srcs = ["packages/native/**/*"],
    command = "node ../../node_modules/vitest/vitest.mjs run --globals",
    coverage_per_test = True,
    coverage_sources = ["packages/native/product.cjs", "packages/native/unused.cjs"],
    package = "native",
    package_dir = "packages/native",
    source_dirs = ["packages/native"],
    task = "test",
)
