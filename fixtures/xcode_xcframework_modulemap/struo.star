xcode_workspace(
    name = "consumer_workspace",
    srcs = [
        "Consumer.xcodeproj/project.pbxproj",
        "Consumer.swift",
        "Authored.h",
        "Authored.modulemap",
        "Vendor/Prebuilt.xcframework/Info.plist",
    ],
    project = "Consumer.xcodeproj",
)
