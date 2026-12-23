android_library(
    name = "Greeting",
    srcs = ["src/main/**/*.kt"],
    manifest = "AndroidManifest.xml",
    namespace = "dev.struo.greeting",
    resource_files = [],
)

android_local_test(
    name = "GreetingTests",
    srcs = ["src/test/**/*.kt"],
    deps = ["./Greeting"],
    labels = ["unit"],
)
