def apps_ios():
    apple_library(
        name = "Selecty",
        srcs = ["Selecty/Sources/*.swift"],
        defines = select({"default": [], "ios:device": ["DEVICE_BUILD"], "ios:simulator": ["SIM_BUILD"]}),
        minimum_os = "17.0",
        platform = "ios",
        sdk_frameworks = select({"default": [], "ios": ["UIKit"], "macos": ["AppKit"]}),
        sdk_variant = "simulator",
    )

directory("apps/ios", apps_ios)
