pytest_test(
    name = "PythonTests",
    srcs = ["test_cases.py"],
    batching = "target",
    coverage_per_test = True,
    coverage_sources = ["product.py", "unused.py"],
)
