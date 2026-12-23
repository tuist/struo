def tools_Hello():
    apple_executable(
        name = "hello",
        srcs = ["Sources/**/*.swift"],
        minimum_os = "13.0",
        platform = "macos",
    )

directory("tools/Hello", tools_Hello)
