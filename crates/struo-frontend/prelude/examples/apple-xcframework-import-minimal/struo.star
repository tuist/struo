apple_xcframework_import(
    name = "Example",
    srcs = ["Example.xcframework/Info.plist"],
    arch = "arm64",
    bundle = "Example.xcframework",
    platform = "macos",
)
