java_import(
    name = "Quotes",
    jars = ["libs/quotes.jar"],
)

kotlin_jvm_test(
    name = "QuoteTests",
    srcs = ["src/test/kotlin/**/*.kt"],
    deps = ["./Quotes"],
)
