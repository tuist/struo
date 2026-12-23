cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock", "src/**/*.rs"],
    resolver_inputs = ["Cargo.toml", "Cargo.lock"],
)
