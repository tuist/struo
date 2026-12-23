def ui():
    apple_framework(
        name = "UI",
        srcs = ["UI/Sources/*.swift"],
        bundle_id = "dev.struo.UI",
        minimum_os = "17.0",
        platform = "ios",
        sdk_variant = "simulator",
    )

directory("ui", ui)
