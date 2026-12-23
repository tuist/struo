nx_workspace(
    name = "nx",
    srcs = ["nx.json", "package.json", "graph.json"],
    graph_file = "graph.json",
    resolver_inputs = ["nx.json", "package.json", "**/project.json", "**/package.json"],
)
