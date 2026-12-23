apple_test_bundle(
    name = "AppTests",
    srcs = ["AppTests.swift"],
    minimum_os = "17.0",
    platform = "ios",
    sdk_variant = "simulator",
)
