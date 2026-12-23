def macros_identity():
    rust_proc_macro(
        name = "identity",
        srcs = ["src/**/*.rs"],
        crate_name = "identity",
        edition = "2021",
    )

directory("macros/identity", macros_identity)
