use_infrastructure(
    execution = {"provider": "remote_tests"},
)

infrastructure(
    name = "remote_tests",
    image = "node:22.18.0-alpine",
    kind = "microsandbox",
)
