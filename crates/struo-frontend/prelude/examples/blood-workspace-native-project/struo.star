blood_workspace(
    name = "blood",
    srcs = ["workspace.blood"],
    resolver_inputs = ["workspace.blood", "package.lock", "**/package.blood"],
)
