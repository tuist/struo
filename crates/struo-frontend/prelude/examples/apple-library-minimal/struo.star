def apps_Hello():
    apple_library(
        name = "Hello",
        srcs = ["Sources/**/*.swift"],
        minimum_os = "17.0",
        platform = "ios",
    )

directory("apps/Hello", apps_Hello)
