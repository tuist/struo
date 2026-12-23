def shared_swift():
    swift_android_library(
        name = "SharedSwift",
        srcs = ["Sources/**/*.swift"],
        android_abi = "arm64-v8a",
        module_name = "SharedSwift",
    )

directory("shared/swift", shared_swift)
