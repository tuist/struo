def apps_macos():
    apple_library(
        name = "AppCore",
        srcs = ["Sources/AppCore/**/*.swift"],
        minimum_os = "14.0",
        platform = "macos",
    )

    apple_test_bundle(
        name = "AppTests",
        srcs = ["Sources/AppTests/**/*.swift"],
        deps = ["./AppCore"],
        labels = ["swift-testing"],
        minimum_os = "14.0",
        platform = "macos",
        swift_testing = True,
    )

directory("apps/macos", apps_macos)
