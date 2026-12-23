apple_xcframework_import(
    name = "Earlier",
    bundle = "Earlier.xcframework",
    platform = "macos",
)

apple_xcframework_import(
    name = "Twin",
    bundle = "Twin.xcframework",
    platform = "macos",
)

apple_framework(
    name = "Consumer",
    srcs = ["Consumer.swift", "Parts/*.swift"],
    deps = ["Twin"],
    linkopts = [
        "-Xlinker",
        "-ObjC",
        "-framework",
        "XCTest",
        "-Xlinker",
        "-rpath",
        "-Xlinker",
        "@loader_path/Frameworks",
    ],
    minimum_os = "26.0",
    platform = "macos",
)
