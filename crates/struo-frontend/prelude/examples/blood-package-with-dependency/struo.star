blood_workspace(
    name = "blood",
    srcs = ["package.blood"],
    resolver_inputs = ["package.blood", "package.lock", "**/package.blood"],
)
