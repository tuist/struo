cargo_workspace(
    name = "cargo",
    manifest = "rust/Cargo.toml",
    lockfile = "rust/Cargo.lock",
    resolver_inputs = ["rust/Cargo.toml", "rust/Cargo.lock", "rust/**/Cargo.toml", "plugins/*/rust/Cargo.toml"],
)
