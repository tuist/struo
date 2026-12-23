elixir_library(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    app_name = "greeting",
    mix_env = "test",
)

elixir_test(
    name = "greeting_test",
    srcs = ["test/**/*.exs"],
    deps = ["./greeting"],
    labels = ["unit"],
)
