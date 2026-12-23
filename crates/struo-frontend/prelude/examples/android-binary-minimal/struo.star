def apps_hello():
    android_resource(
        name = "HelloResources",
        manifest = "ResourcesManifest.xml",
        min_sdk_version = 23,
        package = "dev.struo.hello",
        resource_files = ["res/**"],
    )

    android_library(
        name = "Greeting",
        srcs = ["src/**/*.java"],
        deps = ["./HelloResources"],
        manifest = "LibraryManifest.xml",
        min_sdk_version = 23,
        namespace = "dev.struo.greeting",
        resource_files = [],
    )

    android_binary(
        name = "Hello",
        srcs = ["src/**/*.kt"],
        deps = ["./Greeting"],
        application_id = "dev.struo.hello",
        manifest = "AndroidManifest.xml",
        min_sdk_version = 23,
        resource_files = [],
        version_code = 1,
        version_name = "1.0",
    )

directory("apps/hello", apps_hello)
