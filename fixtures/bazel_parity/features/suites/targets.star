def targets():
    rust_test(name = "fast", srcs = ["fast.rs"], crate_root = "fast.rs", size = "small", labels = ["unit"])

    rust_test(name = "slow", srcs = ["slow.rs"], crate_root = "slow.rs", labels = ["unit", "slow"])

    rust_test(name = "manual_one", srcs = ["manual_one.rs"], crate_root = "manual_one.rs", size = "small", labels = ["unit", "manual"])

    rust_test(name = "broken_large", srcs = ["broken_large.rs"], crate_root = "broken_large.rs", size = "large", labels = ["unit"])

    test_suite(name = "quick", tags = ["unit", "small", "-slow"])

    test_suite(name = "not_large", tags = ["-large"])

    test_suite(name = "everything")
