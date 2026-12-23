def targets():
    rust_binary(
        name = "report",
        srcs = ["src/main.rs"],
        crate_name = "report",
        crate_root = "src/main.rs",
        edition = "2021",
        deps = ["features/headers/combined"],
    )
