load("apps/hello/targets.star", apps_hello = "targets")
load("crates/greeting/targets.star", crates_greeting = "targets")
load("features/compat/targets.star", features_compat = "targets")
load("features/flags/targets.star", features_flags = "targets")
load("features/generator/targets.star", features_generator = "targets")
load("features/headers/targets.star", features_headers = "targets")
load("features/macros/targets.star", features_macros = "targets")
load("features/report/targets.star", features_report = "targets")
load("features/select/targets.star", features_select = "targets")
load("features/suites/targets.star", features_suites = "targets")
load("native/answer/targets.star", native_answer = "targets")

# Workspace root. Bazel splits this role between MODULE.bazel, .bazelrc and
# the root BUILD.bazel. Struo pins rustc in mise.toml, selects the release
# configuration with `--config token=release`, and registers rule modules
# when a struo.star loads them. This file keeps the Bazel workspace in this
# comparison fixture out of Struo's graph and declares the build settings.


# Bazel declares these in features/flags and features/compat; Struo keeps
# flags, config settings and platforms in the workspace root.
string_flag(name = "mode", build_setting_default = "fast", values = ["fast", "opt"])
bool_flag(name = "lto", build_setting_default = False)

config_setting(name = "opt_linux", match_all = ["linux", "mode=opt"])
config_setting(name = "opt", match_all = ["mode=opt"])
config_setting(name = "lto_on", match_all = ["lto=true"])

platform(name = "linux_musl", os = "linux", arch = "x86_64", tokens = ["musl"])

directory("apps/hello", apps_hello)


directory("crates/greeting", crates_greeting)


directory("features/compat", features_compat)


directory("features/flags", features_flags)


directory("features/generator", features_generator)


directory("features/headers", features_headers)


directory("features/macros", features_macros)


directory("features/report", features_report)


directory("features/select", features_select)


directory("features/suites", features_suites)


directory("native/answer", native_answer)

workspace(
    exclude = ["MODULE.bazel"],
)
