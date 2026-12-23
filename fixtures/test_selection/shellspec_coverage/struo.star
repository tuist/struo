shellspec_test(
    name = "ShellTests",
    srcs = ["product_spec.sh"],
    coverage_per_test = True,
    coverage_sources = ["product.sh", "unused.sh", "lifecycle.sh"],
    data = ["product.sh", "lifecycle.sh"],
)
