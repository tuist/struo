android_binary(
    name = "GreetingApp",
    srcs = ["src/main/**/*.kt"],
    application_id = "dev.struo.greeting",
    manifest = "AndroidManifest.xml",
    namespace = "dev.struo.greeting",
    resource_files = [],
)

android_binary(
    name = "GreetingInstrumentationApk",
    srcs = ["src/androidTest/**/*.kt"],
    application_id = "dev.struo.greeting.test",
    instruments = "./GreetingApp",
    manifest = "AndroidTestManifest.xml",
    namespace = "dev.struo.greeting.test",
    resource_files = [],
)

android_instrumentation_test(
    name = "GreetingInstrumentationTests",
    deps = ["./GreetingApp", "./GreetingInstrumentationApk"],
    instrumentation_runner = "dev.struo.greeting.StruoInstrumentationRunner",
    labels = ["device"],
    test_app = "./GreetingInstrumentationApk",
)
