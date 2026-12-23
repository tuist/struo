def apps_ios():
    apple_library(
        name = "AppCore",
        srcs = ["AppCore/Sources/*.swift"],
        minimum_os = "17.0",
        platform = "ios",
    )

    apple_library(
        name = "Greeter",
        srcs = ["Greeter/Sources/*.swift"],
        deps = ["./AppCore"],
        minimum_os = "17.0",
        platform = "ios",
    )

directory("apps/ios", apps_ios)
