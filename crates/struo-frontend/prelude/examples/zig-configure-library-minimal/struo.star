zig_library(
    name = "math",
    srcs = ["src/**/*.zig"],
    import_name = "math",
    main = "src/math.zig",
)

zig_configure(
    name = "math_release",
    deps = ["./math"],
    mode = "release_fast",
    output = "static",
    threaded = "single",
)
