def apps_ios():
    apple_library(
        name = "DefinesGuard",
        srcs = ["DefinesGuard/Sources/*.swift"],
        defines = ["STRUO_DEFINES_PRESENT"],
        emit_dsym = True,
        minimum_os = "17.0",
        platform = "ios",
    )

directory("apps/ios", apps_ios)
