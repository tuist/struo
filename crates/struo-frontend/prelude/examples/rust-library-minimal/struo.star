def crates_hello():
    rust_library(
        name = "hello",
        srcs = ["src/**/*.rs"],
        crate_name = "hello",
        edition = "2021",
    )

directory("crates/hello", crates_hello)
