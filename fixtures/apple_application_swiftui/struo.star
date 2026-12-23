def apps_ios():
    apple_application(
        name = "App",
        srcs = ["App/Sources/*.swift"],
        deps = ["../../ui/UI"],
        bundle_id = "dev.struo.demo.App",
        families = ["iphone"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_frameworks = ["SwiftUI", "Foundation"],
        sdk_variant = "simulator",
    )

directory("apps/ios", apps_ios)

def models():
    apple_library(
        name = "Models",
        srcs = ["Models/Sources/*.swift"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "simulator",
    )

directory("models", models)

def ui_targets():
    apple_framework(
        name = "UI",
        srcs = ["UI/Sources/*.swift"],
        deps = ["../models/Models"],
        bundle_id = "dev.struo.demo.UI",
        minimum_os = "17.0",
        platform = "ios",
        sdk_frameworks = ["SwiftUI", "Foundation"],
        sdk_variant = "simulator",
    )

directory("ui", ui_targets)
