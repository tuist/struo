cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock"],
    build_script_tools = [],
    features = ["extra"],
    no_default_features = True,
    target = "x86_64-unknown-linux-gnu",
)
