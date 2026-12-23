def apps_Hello():
    apple_application(
        name = "Hello",
        srcs = ["Sources/**/*.swift"],
        bundle_id = "dev.struo.Hello",
        families = ["iphone"],
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "device",
    )

    apple_thinned_package(
        name = "HelloThinned",
        deps = ["./Hello"],
        device_model = "iPhone17,1",
    )

directory("apps/Hello", apps_Hello)
