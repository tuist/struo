kotlin_jvm_library(
    name = "Greeting",
    srcs = ["src/main/kotlin/dev/struo/greeting/**/*.kt"],
)

kotlin_jvm_test(
    name = "GreetingTests",
    srcs = ["src/test/kotlin/dev/struo/greeting/**/*.kt"],
    deps = ["./Greeting"],
    labels = ["unit"],
)
