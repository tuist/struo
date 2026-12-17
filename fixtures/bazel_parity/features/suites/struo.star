# Suites select tests by labels, as Bazel suites select by tags. Bazel counts
# a test's size as a tag, so the tests list their size as a label here. The
# tests that fail must stay out of the suites that pass: `manual_one` because
# a suite without `tests` skips `manual` tests, and `broken_large` because of
# the size filter.
rust_test(name = "fast", srcs = ["fast.rs"], crate_root = "fast.rs", labels = ["unit", "small"])

rust_test(name = "slow", srcs = ["slow.rs"], crate_root = "slow.rs", labels = ["unit", "slow", "medium"])

rust_test(name = "manual_one", srcs = ["manual_one.rs"], crate_root = "manual_one.rs", labels = ["unit", "manual", "small"])

rust_test(name = "broken_large", srcs = ["broken_large.rs"], crate_root = "broken_large.rs", labels = ["unit", "large"])

test_suite(name = "quick", tags = ["unit", "small", "-slow"])

test_suite(name = "not_large", tags = ["-large"])

test_suite(name = "everything")
