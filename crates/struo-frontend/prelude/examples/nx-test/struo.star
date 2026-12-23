nx_test(
    name = "hello__test",
    srcs = ["test.js"],
    commands = ["node test.js"],
    executor = "nx:run-commands",
    project = "hello",
    runnable = True,
    task = "test",
)
