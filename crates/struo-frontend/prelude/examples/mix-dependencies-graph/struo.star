mix_dependencies(
    name = "deps",
    srcs = ["mix.exs", "mix.lock", "dependency/mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock", "dependency/mix.exs"],
)

elixir_library(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    deps = ["./deps"],
    app_name = "graph_greeting",
)
