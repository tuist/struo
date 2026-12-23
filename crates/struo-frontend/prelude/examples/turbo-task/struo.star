turbo_task(
    name = "greeting__build",
    srcs = ["packages/greeting/**/*.js"],
    command = "node build.js",
    outputs = ["packages/greeting/dist/**"],
    package = "@example/greeting",
    package_dir = "packages/greeting",
    source_dirs = ["packages/greeting"],
    task = "build",
)
