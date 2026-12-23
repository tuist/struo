apple_artifact_bundle_import(
    name = "Example",
    srcs = ["Example.artifactbundle/info.json"],
    arch = "arm64",
    bundle = "Example.artifactbundle",
    platform = "macos",
)
