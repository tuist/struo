bazel_workspace(
    name = "bazel",
    srcs = ["MODULE.bazel", "BUILD.bazel", "rules.bzl", "tools/**/*"],
    native_flags = ["--host_platform=//:host", "--platforms=//:host"],
    query = "kind('example_.* rule', //:*)",
    resolver_inputs = ["MODULE.bazel", "MODULE.bazel.lock", "tools/MODULE.bazel"],
)
