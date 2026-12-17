# Workspace root. Bazel splits this role between MODULE.bazel, .bazelrc and
# the root BUILD.bazel. Struo pins rustc in mise.toml, selects the release
# configuration with `--config token=release`, and registers rule modules
# when a struo.star loads them, so this file only has to keep the Bazel
# workspace in this comparison fixture out of Struo's graph.
workspace(exclude = ["MODULE.bazel"])
