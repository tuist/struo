mix_workspace(
    name = "mix",
    srcs = ["mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock", ".formatter.exs", "config/**/*.exs"],
)
