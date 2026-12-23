def apps_ios():
    apple_application(
        name = "App",
        srcs = ["Sources/App/**/*.swift"],
        bundle_id = "dev.struo.App",
        families = ["iphone"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "device",
    )

    apple_thinned_package(
        name = "AppThinned",
        deps = ["./App"],
        device_model = "iPhone17,1",
    )

directory("apps/ios", apps_ios)
