cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock"],
    resolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml", ".cargo/config", ".cargo/config.toml"],
)
