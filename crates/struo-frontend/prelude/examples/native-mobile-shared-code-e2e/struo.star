swift_android_library(
    name = "SharedSwiftAndroid",
    srcs = ["shared/swift/Sources/**/*.swift"],
    module_name = "SharedSwift",
    target = "aarch64-unknown-linux-android",
)

kotlin_apple_framework(
    name = "SharedKotlinApple",
    srcs = ["shared/kotlin/Sources/**/*.kt"],
    arch = "arm64",
    module_name = "SharedKotlin",
    platform = "ios",
    product_name = "SharedKotlin",
    sdk_variant = "simulator",
)

rust_mobile_library(
    name = "SharedRust",
    srcs = ["shared/rust/src/**/*.rs"],
    android_abi = "arm64-v8a",
    android_target = "aarch64-linux-android",
    apple_target = "aarch64-apple-ios-sim",
    crate_name = "shared_rust",
    crate_root = "shared/rust/src/lib.rs",
)

android_binary(
    name = "AndroidApp",
    srcs = ["android/src/**/*.kt"],
    deps = ["./SharedSwiftAndroid", "./SharedRust"],
    application_id = "dev.struo.shared",
    emulator_device = "struo_example",
    launch_activity = ".MainActivity",
    manifest = "android/AndroidManifest.xml",
    min_sdk_version = 23,
    resource_dirs = ["android/res"],
    resource_files = ["android/res/**"],
    version_code = 1,
    version_name = "1.0",
)

apple_application(
    name = "AppleApp",
    srcs = ["apple/Sources/**/*.swift"],
    deps = ["./SharedKotlinApple", "./SharedRust"],
    bundle_id = "dev.struo.Shared",
    families = ["iphone"],
    minimum_os = "17.0",
    platform = "ios",
    sdk_variant = "simulator",
)
