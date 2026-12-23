xcode_workspace(
    name = "generated",
    srcs = [
        "Generated.xcodeproj/project.pbxproj",
        "Hello.swift",
        "Packages/Shared/Package.swift",
        "Packages/Shared/Sources/Shared/Shared.swift",
    ],
    project = "Generated.xcodeproj",
)
