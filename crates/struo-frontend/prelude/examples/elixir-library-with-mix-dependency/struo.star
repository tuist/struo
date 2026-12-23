mix_dependencies(
    name = "mix_dependencies",
    srcs = ["mix.exs", "mix.lock", "mix-dependencies.json"],
    graph_file = "mix-dependencies.json",
    lockfile = "mix.lock",
    manifest = "mix.exs",
    path_dependencies = {"local_helper": "./local_helper"},
    resolver_inputs = ["mix.exs", "mix.lock", "mix-dependencies.json", "local_helper/mix.exs"],
    vendor_dir = "deps",
)

elixir_library(
    name = "local_helper",
    srcs = ["local_helper/lib/**/*.ex"],
    app_name = "local_helper",
)

elixir_library(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    deps = ["./mix_dependencies"],
    app_name = "greeting",
)
