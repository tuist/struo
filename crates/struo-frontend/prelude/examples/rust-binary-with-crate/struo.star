cargo_dependencies(
    name = "cargo_dependencies",
    srcs = [
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
        "cargo-metadata.json",
        "apps/*/Cargo.toml",
    ],
    lockfile = "Cargo.lock",
    manifest = "Cargo.toml",
    packages = ["itoa"],
    resolver_inputs = [
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
        "cargo-metadata.json",
        "apps/*/Cargo.toml",
    ],
    vendor_dir = "third_party/rust/vendor",
)

def apps_hello():
    rust_binary(
        name = "hello",
        srcs = ["src/**/*.rs"],
        deps = ["cargo_dependencies"],
        crate_name = "hello",
        edition = "2021",
        rustc_env = {
            "CARGO_MANIFEST_DIR": "apps/hello",
            "CARGO_PKG_NAME": "hello",
            "CARGO_PKG_VERSION": "0.0.0",
        },
    )

directory("apps/hello", apps_hello)
