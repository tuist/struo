load("rules/macros.star", "rust_crate")

def targets():
    rust_crate(
        name = "greeting",
        crate_features = select({
            "release": ["release"],
            "default": [],
        }),
        deps = ["native/answer/answer"],
    )

    rust_test(
        name = "greeting_unit_test",
        crate = "./greeting",
    )

    test_suite(
        name = "all_tests",
        tests = [
            "./greeting_test",
            "./greeting_unit_test",
        ],
    )
