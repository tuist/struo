nx_task(
    name = "hello_world__build",
    srcs = ["apps/hello-world/**/*.js"],
    outputs = ["dist/apps/hello-world"],
    project = "hello-world",
    project_root = "apps/hello-world",
    task = "build",
)
