def App():
    xcode_workspace(
        name = "workspace",
        srcs = ["**/*"],
        configuration = "Development",
        project = "Fetch.xcworkspace",
    )

directory("App", App)
