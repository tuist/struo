xcode_workspace(
    name = "feature_workspace",
    srcs = [
        "Feature.xcodeproj/project.pbxproj",
        "Sources/Feature/**/*.swift",
        "Vendor/RustComponents.xcframework/Info.plist",
    ],
    project = "Feature.xcodeproj",
)
