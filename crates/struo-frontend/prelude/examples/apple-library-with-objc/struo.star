def apps_Hello():
    apple_library(
        name = "Hello",
        srcs = ["Sources/**/*.swift", "Sources/**/*.m"],
        bridging_header = "Sources/Hello-Bridging-Header.h",
        exported_headers = ["Sources/Bridge.h"],
        minimum_os = "17.0",
        platform = "ios",
    )

directory("apps/Hello", apps_Hello)
