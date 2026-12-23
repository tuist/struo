zig_dependency_update(
    name = "update",
    srcs = ["build.zig.zon"],
    updates = {"local": {"path": "local"}},
)
