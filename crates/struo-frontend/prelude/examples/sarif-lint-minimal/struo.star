github_release(name = "ruff", repository = "astral-sh/ruff")

sarif_lint(
    name = "lint",
    srcs = ["src/**/*.py"],
    command = ["ruff", "check", "--output-format", "sarif", "$(SRCS)"],
    tools = ["./ruff"],
)
