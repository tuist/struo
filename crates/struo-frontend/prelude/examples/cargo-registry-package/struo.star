load("package.star", "registry_example")

modules(
    paths = ["package.star"],
)

registry_example(
    name = "resolution",
)

cargo_registry_metadata(
    name = "registry",
    url = "https://index.crates.io/config.json",
)

cargo_source(
    name = "source",
    checksum = "8f42a60cbdf9a97f5d2305f08a87dc4e09308d1276d28c869c684d7777685682",
    url = "https://static.crates.io/crates/itoa/itoa-1.0.18.crate",
)

cargo_graph_definitions(
    name = "definitions",
)

cargo_compile_unit(
    name = "ready",
    deps = ["itoa"],
)

rust_binary(
    name = "app",
    srcs = ["src/main.rs"],
    deps = ["itoa"],
    dependencies = {"acquisition_deps": ["sources"], "readiness_deps": ["ready"]},
)

cargo_source_set(
    name = "sources",
    deps = ["source"],
)
