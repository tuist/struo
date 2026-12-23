def apps_Hello():
    apple_application(
        name = "Hello",
        srcs = ["Sources/**/*.swift"],
        bundle_id = "dev.struo.Hello",
        families = ["iphone"],
        minimum_os = "17.0",
        platform = "ios",
    )

directory("apps/Hello", apps_Hello)
