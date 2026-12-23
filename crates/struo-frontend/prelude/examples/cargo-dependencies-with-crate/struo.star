cargo_dependencies(
    name = "dependencies",
    srcs = ["Cargo.toml"],
)

rust_binary(
    name = "hello",
    srcs = ["src/main.rs"],
    deps = ["dependencies"],
    cargo_package = "hello",
    crate_name = "hello",
    edition = "2021",
)
