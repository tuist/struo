xcode_workspace(
    name = "HarborWorkspace",
    srcs = [
        "Harbor.xcworkspace/contents.xcworkspacedata",
        "Harbor.xcodeproj/project.pbxproj",
        "Dependencies/ThirdParty/ThirdParty.xcodeproj/project.pbxproj",
    ],
    project = "Harbor.xcworkspace",
)
