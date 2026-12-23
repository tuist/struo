kotlin_jvm_library(
    name = "Product",
    srcs = ["Product.kt", "Unused.kt"],
)

kotlin_jvm_test(
    name = "KotlinTests",
    srcs = ["ProductTest.kt"],
    deps = ["Product"],
    coverage_per_test = True,
    coverage_sources = ["Product.kt", "Unused.kt"],
    jacoco_agent = "tools/jacocoagent.jar",
    jacoco_cli = "tools/jacococli.jar",
)
