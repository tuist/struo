def libs_greeting():
    android_library(
        name = "Greeting",
        srcs = ["src/**/*.kt"],
        manifest = "AndroidManifest.xml",
        namespace = "dev.struo.greeting",
    )

directory("libs/greeting", libs_greeting)
