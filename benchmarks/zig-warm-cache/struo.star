load("group.star", "zig_benchmark_group")

zig_benchmark_group(
    name = "all",
    deps = ["first", "second", "third"],
)

zig_binary(
    name = "first",
    srcs = ["src/main.zig"],
    emit_docs = False,
    main = "src/main.zig",
    strip = True,
    zig_version = "0.16.0",
)

zig_binary(
    name = "second",
    srcs = ["src/main.zig"],
    emit_docs = False,
    main = "src/main.zig",
    strip = True,
    zig_version = "0.16.0",
)

zig_binary(
    name = "third",
    srcs = ["src/main.zig"],
    emit_docs = False,
    main = "src/main.zig",
    strip = True,
    zig_version = "0.16.0",
)
