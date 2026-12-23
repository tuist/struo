cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml"],
    build_script_tools = [],
    features = ["extra"],
    no_default_features = True,
    resolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml"],
    target = "x86_64-unknown-linux-gnu",
)
