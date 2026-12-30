cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml"],
    resolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml", ".cargo/config.toml"],
    features = ["laravel-rust/database-sqlite"],
)
