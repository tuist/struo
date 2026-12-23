nix_closure(
    name = "hello",
    srcs = ["graph.json"],
    derivation = "/nix/store/22222222222222222222222222222222-hello-2.12.1.drv",
    seed_export = "seed.export",
    store_output = "/nix/store/33333333333333333333333333333333-hello-2.12.1",
    system = "x86_64-linux",
)
