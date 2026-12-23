cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "src/**/*.rs"],
    resolver_inputs = ["Cargo.toml"],
)
