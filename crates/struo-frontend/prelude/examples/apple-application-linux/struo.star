apple_library(
    name = "Core",
    srcs = ["Sources/Core/*.swift"],
    minimum_os = "17.0",
    platform = "ios",
    sdk_variant = "device",
)

apple_application(
    name = "Hello",
    srcs = ["Sources/Hello/*.swift"],
    deps = ["Core"],
    bundle_id = "dev.struo.hello",
    minimum_os = "17.0",
    platform = "ios",
    sdk_variant = "device",
)
