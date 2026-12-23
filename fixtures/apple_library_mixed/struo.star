def apps_ios():
    apple_library(
        name = "Mixed",
        srcs = ["Mixed/Sources/*.swift", "Mixed/Sources/*.m"],
        bridging_header = "Mixed/include/Mixed-Bridging.h",
        enable_modules = True,
        exported_headers = ["Mixed/include/MixedObjC.h"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_frameworks = ["Foundation"],
    )

directory("apps/ios", apps_ios)
