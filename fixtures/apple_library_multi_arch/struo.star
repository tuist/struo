def apps_ios():
    apple_library(
        name = "Universal",
        srcs = ["Universal/Sources/*.swift"],
        archs = ["arm64", "x86_64"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "simulator",
    )

directory("apps/ios", apps_ios)
