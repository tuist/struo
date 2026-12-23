javascript_dependencies(
    name = "deps",
    resolver_inputs = ["package.json", "package-lock.json"],
)

javascript_build(
    name = "cli",
    srcs = ["build.js"],
    deps = ["node_modules"],
    outputs = ["product.txt"],
    script = "build",
)
