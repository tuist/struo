zig_library(
    name = "math",
    srcs = ["src/**/*.zig"],
    import_name = "math",
    main = "src/math.zig",
)

zig_binary(
    name = "hello",
    srcs = ["src/**/*.zig"],
    deps = ["./math"],
    main = "src/main.zig",
)
