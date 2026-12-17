load("rules/macros.star", "rust_crate")

rust_crate(
    name = "greeting",
    crate_features = select({
        "release": ["release"],
        "default": [],
    }),
    deps = ["native/answer/answer"],
)
