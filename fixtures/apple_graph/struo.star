def apps_ios():
    apple_library(
        name = "AppCore",
        srcs = ["Sources/AppCore/**/*.swift"],
        exported_headers = ["Sources/AppCore/include/AppCore.h"],
        headers = ["Sources/AppCore/include/AppCore.h"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_frameworks = ["Foundation"],
        swift_flags = ["-warnings-as-errors"],
    )

    apple_framework(
        name = "DesignSystem",
        srcs = ["Sources/DesignSystem/**/*.swift"],
        deps = ["./AppCore"],
        bundle_id = "dev.struo.DesignSystem",
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "simulator",
    )

    apple_application(
        name = "App",
        srcs = ["Sources/App/**/*.swift"],
        deps = ["./DesignSystem"],
        bundle_id = "dev.struo.App",
        families = ["iphone", "ipad"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "simulator",
    )

    apple_test_bundle(
        name = "AppTests",
        srcs = ["Sources/AppTests/**/*.swift"],
        deps = ["./AppCore"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "simulator",
    )

directory("apps/ios", apps_ios)
