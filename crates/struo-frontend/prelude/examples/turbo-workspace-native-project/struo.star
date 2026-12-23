turbo_workspace(
    name = "turbo",
    srcs = ["turbo.json", "package.json", "graph.json"],
    graph_file = "graph.json",
    resolver_inputs = ["turbo.json", "package.json", "**/package.json"],
)
