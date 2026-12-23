turbo_test(
    name = "hello__test",
    srcs = ["test.js"],
    command = "node test.js",
    package = "hello",
    source_dirs = [""],
    task = "test",
)
