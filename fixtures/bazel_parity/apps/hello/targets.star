load("rules/stamp.star", "stamp")

def targets():
    rust_binary(
        name = "hello",
        srcs = ["src/main.rs"],
        crate_name = "hello",
        crate_root = "src/main.rs",
        edition = "2021",
        deps = ["crates/greeting/greeting"],
    )

    stamp(
        name = "version",
        text = "hello 0.1.0",
    )
