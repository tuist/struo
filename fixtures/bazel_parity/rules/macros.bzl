load("@rules_rust//rust:defs.bzl", "rust_library", "rust_test")

def rust_crate(name, deps = [], **kwargs):
    """A Rust library and its integration tests."""
    rust_library(
        name = name,
        srcs = native.glob(["src/**/*.rs"]),
        deps = deps,
        **kwargs
    )
    rust_test(
        name = name + "_test",
        srcs = native.glob(["tests/**/*.rs"]),
        deps = [":" + name],
    )
