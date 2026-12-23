zig_binary(
    name = "generator",
    srcs = ["generator.zig"],
    emit_docs = False,
    main = "generator.zig",
    strip = True,
)

zig_generated_library(
    name = "generated",
    srcs = ["module.txt"],
    deps = ["base"],
    dependencies = {"generator": ["generator"]},
    args = ["{output}", "module.txt"],
)

zig_library(
    name = "base",
    srcs = ["base.zig"],
    main = "base.zig",
)

zig_test(
    name = "check",
    srcs = ["check.zig"],
    deps = ["generated"],
    main = "check.zig",
    strip = True,
)
