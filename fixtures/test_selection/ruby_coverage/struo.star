rspec_test(
    name = "RSpecTests",
    srcs = ["product_spec.rb"],
    batching = "target",
    coverage_per_test = True,
    coverage_sources = ["product.rb", "unused.rb"],
)

minitest_test(
    name = "MinitestFiles",
    srcs = ["test_product.rb"],
    batching = "target",
    coverage_per_test = True,
    coverage_sources = ["product.rb", "unused.rb"],
)
