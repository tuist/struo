shellspec_test(
    name = "cli_e2e",
    srcs = ["spec/**/*_spec.sh"],
    data = ["spec/spec_helper.sh"],
    env = {"PATH": "__CLEAN_PATH__", "STRUO_BIN": "__STRUO_BIN__"},
    labels = ["e2e", "shell"],
    shellspec = "__SHELLSPEC_BIN__",
)
