zig_options(
    name = "build_options",
    option_types = {"port": "?u16"},
    options = {"enabled": True, "greeting": "hello"},
)

zig_test(
    name = "options_test",
    srcs = ["src/options_test.zig"],
    deps = ["build_options"],
    main = "src/options_test.zig",
    strip = True,
)
