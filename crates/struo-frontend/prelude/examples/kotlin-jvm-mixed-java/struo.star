kotlin_jvm_library(
    name = "Greeting",
    srcs = ["src/main/kotlin/**/*.kt", "src/main/java/**/*.java"],
)

kotlin_jvm_test(
    name = "GreetingTests",
    srcs = ["src/test/kotlin/**/*.kt", "src/test/java/**/*.java"],
    deps = ["./Greeting"],
    labels = ["unit"],
)
