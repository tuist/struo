apple_application(
    name = "Hello",
    srcs = ["Sources/**/*.swift"],
    bundle_id = "dev.struo.Hello",
    minimum_os = "14.0",
    platform = "macos",
    resources = ["Resources/greeting.txt"],
    sdk_frameworks = ["SwiftUI"],
)
