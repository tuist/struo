gradle_dependencies(
    name = "deps",
    srcs = ["gradle.lockfile", "gradle/verification-metadata.xml", "gradle/libs.versions.toml"],
    artifacts = {"com.squareup.okio:okio": ""},
)

kotlin_jvm_test(
    name = "QuoteTests",
    srcs = ["src/test/kotlin/**/*.kt"],
    dependencies = {
        "provided_deps": ["./deps.configuration.testCompileClasspath"],
        "runtime_deps": ["./deps.configuration.testRuntimeClasspath"],
    },
    test_framework = "junit4",
)
