mix_project(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    app_name = "greeting",
    manifest = "mix.exs",
)

mix_release(
    name = "release",
    srcs = ["mix.exs"],
    deps = ["./greeting"],
    manifest = "mix.exs",
)
