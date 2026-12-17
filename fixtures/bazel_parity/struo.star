# Workspace root. Bazel splits this role between MODULE.bazel, .bazelrc and
# the root BUILD.bazel. Struo pins rustc in mise.toml, selects the release
# configuration with `--config token=release`, and registers rule modules
# when a struo.star loads them. This file keeps the Bazel workspace in this
# comparison fixture out of Struo's graph and declares the build settings.
workspace(exclude = ["MODULE.bazel"])

# Bazel declares these in features/flags and features/compat; Struo keeps
# flags, config settings and platforms in the workspace root.
string_flag(name = "mode", build_setting_default = "fast", values = ["fast", "opt"])
bool_flag(name = "lto", build_setting_default = False)

config_setting(name = "opt_linux", match_all = ["linux", "mode=opt"])
config_setting(name = "opt", match_all = ["mode=opt"])
config_setting(name = "lto_on", match_all = ["lto=true"])

platform(name = "linux_musl", os = "linux", arch = "x86_64", tokens = ["musl"])
