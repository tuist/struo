go_workspace(
    name = "go",
    srcs = ["go.mod"],
    resolver_inputs = ["go.mod", "go.sum", "vendor/modules.txt"],
)
