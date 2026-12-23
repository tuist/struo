def res_shared():
    android_resource(
        name = "SharedResources",
        manifest = "AndroidManifest.xml",
        min_sdk_version = 23,
        package = "dev.struo.shared",
        resource_files = ["res/**"],
    )

directory("res/shared", res_shared)
