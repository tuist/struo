zig_dependencies(
    name = "zig_dependencies",
    srcs = ["build.zig.zon", "third_party/zig/**/build.zig.zon"],
    manifest = "build.zig.zon",
    module_paths = {"math": "third_party/zig/math/source/entry.zig"},
    package_paths = {"math-1.0.0-N3AjZe8AAAA_BHML9VFPGVQiHPOsQpQ9CpiaVtRYkACI": "third_party/zig/math"},
    resolver_inputs = ["build.zig.zon", "third_party/zig/**/build.zig.zon"],
    vendor_dir = "third_party/zig",
)

zig_binary(
    name = "hello",
    srcs = ["src/**/*.zig"],
    deps = ["zig_dependencies"],
    main = "src/main.zig",
)
