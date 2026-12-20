def _resolve(ctx):
    return {"roots": ["./itoa"], "deferred": [defer_graph(key = "itoa", after = ["./source"], implementation = "package_ready", promises = {"itoa": "rust_crate"})]}

def package_ready(ctx):
    outputs = ctx["inputs"][ctx["after"][0]]
    source = outputs[0]["output"]
    return {"targets": [{
        "name": "itoa",
        "kind": "rust_crate",
        "dependencies": {"source_deps": ["./source"], "resolution_deps": ["./definitions"]},
        "attrs": {
            "package_name": "itoa",
            "crate_name": "itoa",
            "version": "1.0.18",
            "source": "registry+https://github.com/rust-lang/crates.io-index",
            "checksum": "8f42a60cbdf9a97f5d2305f08a87dc4e09308d1276d28c869c684d7777685682",
            "crate_root": ".struo/out/itoa/cargo-source/src/lib.rs",
            "edition": "2021",
            "_cargo_source_root": source,
            "_cargo_materialized_source_root": ".struo/out/itoa/cargo-source",
        },
    }]}

def _complete(ctx):
    return {}

registry_example = target_kind(
    resolver = _resolve,
    deps = [dep("deps", ["rust_crate"])],
    verbs = [verb("build", [])],
    impl = _complete,
)
