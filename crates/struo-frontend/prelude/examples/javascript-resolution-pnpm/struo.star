javascript_dependencies(
    name = "dependencies",
    lockfile = "pnpm-lock.yaml",
    metadata_generation = "example-1",
    resolution = "update",
)

javascript_registry_metadata(
    name = "registry_metadata",
    generation = "example-1",
    url = "https://registry.npmjs.org/is-number",
)
