rust_library(
    name = "Product",
    srcs = ["product_lib.rs", "product.rs", "unused.rs"],
    coverage = True,
    crate_name = "product",
    crate_root = "product_lib.rs",
)

rust_test(
    name = "RustTests",
    srcs = ["tests.rs"],
    deps = ["Product"],
    coverage_per_test = True,
    coverage_sources = ["product.rs", "unused.rs"],
    crate_root = "tests.rs",
)
