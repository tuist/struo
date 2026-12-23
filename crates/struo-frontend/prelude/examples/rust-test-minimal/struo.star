rust_library(
    name = "hello",
    srcs = ["src/**/*.rs"],
    crate_name = "hello",
    edition = "2021",
)

rust_test(
    name = "hello_tests",
    srcs = ["tests/**/*.rs"],
    deps = ["./hello"],
    crate_name = "hello_tests",
    crate_root = "tests/greeting_test.rs",
    edition = "2021",
    labels = ["unit"],
)
