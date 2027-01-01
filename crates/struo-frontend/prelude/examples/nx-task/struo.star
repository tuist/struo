nx_task(
    name = "hello_world__build",
    srcs = ["apps/hello-world/src/**"],
    commands = ["node -e \"const fs = require('node:fs'); const out = 'dist/apps/hello-world'; fs.rmSync(out, {recursive: true, force: true}); fs.cpSync('apps/hello-world/src', out, {recursive: true})\""],
    executor = "nx:run-commands",
    outputs = ["dist/apps/hello-world"],
    project = "hello-world",
    project_root = "apps/hello-world",
    runnable = True,
    task = "build",
)
