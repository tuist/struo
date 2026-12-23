shellspec_test(
    name = "cli_e2e",
    srcs = ["spec/**/*_spec.sh"],
    data = ["spec/spec_helper.sh"],
    labels = ["e2e", "shell"],
)
