zig_library(
    name = "math",
    srcs = ["src/**/*.zig"],
    import_name = "math",
    main = "src/math.zig",
)

zig_configure_binary(
    name = "hello_release",
    srcs = ["src/**/*.zig"],
    deps = ["./math"],
    main = "src/main.zig",
    mode = "release_safe",
    zigopt = ["-fllvm"],
)
