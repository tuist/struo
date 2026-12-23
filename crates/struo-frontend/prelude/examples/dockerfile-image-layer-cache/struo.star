dockerfile_image(
    name = "base_image",
    execution_mode = "buildkit",
    export_cache = True,
    network = "none",
    pull = False,
)

dockerfile_image(
    name = "image",
    dependencies = {"caches": ["base_image"]},
    dockerfile = "context.Dockerfile",
    execution_mode = "buildkit",
    network = "none",
    pull = False,
)
