def rust_crate(name, deps = [], **kwargs):
    """A Rust library and its integration tests."""
    rust_library(
        name = name,
        srcs = glob(["src/**/*.rs"]),
        crate_name = name,
        edition = "2021",
        deps = deps,
        **kwargs
    )
    rust_test(
        name = name + "_test",
        srcs = glob(["tests/**/*.rs"]),
        crate_name = name + "_test",
        crate_root = "tests/" + name + "_test.rs",
        edition = "2021",
        deps = ["./" + name],
    )
