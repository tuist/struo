elixir_library(
    name = "product",
    srcs = ["lib/*.ex"],
    app_name = "product",
    mix_env = "test",
)

elixir_test(
    name = "ExUnitTests",
    srcs = ["test/*.exs"],
    deps = ["product"],
    coverage_per_test = True,
    coverage_sources = ["lib/*.ex"],
)
