def crates_hello():
    rust_library(
        name = "hello",
        srcs = ["src/**/*.rs", "build.rs"],
        dependencies = {"build_script_deps": ["./hello-build-script"]},
        build_script = "build.rs",
        crate_name = "hello",
        edition = "2021",
    )

    rust_build_script(
        name = "hello-build-script",
        srcs = ["src/**/*.rs", "build.rs"],
        build_script = "build.rs",
        crate_name = "hello",
        edition = "2021",
    )

directory("crates/hello", crates_hello)
