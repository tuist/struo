kotlin_jvm_library(
    name = "Greeting",
    srcs = ["src/main/kotlin/dev/struo/greeting/**/*.kt"],
    module_name = "greeting",
)

kotlin_jvm_binary(
    name = "Hello",
    srcs = ["src/main/kotlin/dev/struo/hello/**/*.kt"],
    deps = ["./Greeting"],
    args = ["Struo"],
    main_class = "dev.struo.hello.MainKt",
)
