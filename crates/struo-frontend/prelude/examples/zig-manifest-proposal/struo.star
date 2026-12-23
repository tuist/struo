zig_manifest_proposal(
    name = "proposal",
    destination = "build.zig.zon",
    proposed = ".{ .dependencies = .{ .local = .{ .path = \"local\" } } }",
    source = ".{ .dependencies = .{} }",
)
