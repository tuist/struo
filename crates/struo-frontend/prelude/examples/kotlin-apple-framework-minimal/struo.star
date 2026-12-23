def shared_kotlin():
    kotlin_apple_framework(
        name = "SharedKotlin",
        srcs = ["Sources/**/*.kt"],
        arch = "arm64",
        module_name = "SharedKotlin",
        platform = "ios",
        sdk_variant = "simulator",
    )

directory("shared/kotlin", shared_kotlin)
