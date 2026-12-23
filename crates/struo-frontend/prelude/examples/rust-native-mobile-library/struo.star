def shared_rust():
    rust_mobile_library(
        name = "SharedRust",
        srcs = ["src/**/*.rs"],
        deps = ["./SharedCore"],
        android_abi = "arm64-v8a",
        android_target = "aarch64-linux-android",
        apple_target = "aarch64-apple-ios",
        crate_name = "shared_rust",
    )

    rust_mobile_library(
        name = "SharedCore",
        srcs = ["core/**/*.rs"],
        android_abi = "arm64-v8a",
        android_target = "aarch64-linux-android",
        apple_target = "aarch64-apple-ios",
        crate_name = "shared_core",
    )

directory("shared/rust", shared_rust)
