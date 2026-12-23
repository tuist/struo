bazel_workspace(
    name = "bazel",
    srcs = ["WORKSPACE", "BUILD", ".bazelrc", ".bazelversion"],
    coverage_per_test = True,
    coverage_sources = ["product.cc", "unused.cc"],
    toolchain_inputs = ["/usr/bin/cc", "/usr/bin/gcov"],
)
