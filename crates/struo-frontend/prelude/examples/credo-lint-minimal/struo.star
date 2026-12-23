credo_lint(
    name = "lint",
    srcs = ["lib/**/*.ex"],
)

workspace(
    exclude = ["mix.exs"],
)
