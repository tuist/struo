rust_library(
    name = "hello",
    srcs = ["src/**/*.rs"],
    crate_name = "hello",
    edition = "2021",
)

rust_test(
    name = "greeting_test",
    srcs = ["tests/greeting_test.rs"],
    deps = ["./hello"],
    crate_name = "greeting_test",
    crate_root = "tests/greeting_test.rs",
    edition = "2021",
)

rust_test(
    name = "length_test",
    srcs = ["tests/length_test.rs"],
    deps = ["./hello"],
    crate_name = "length_test",
    crate_root = "tests/length_test.rs",
    edition = "2021",
)

test_suite(
    name = "all_tests",
    tests = ["./greeting_test", "./length_test"],
)
