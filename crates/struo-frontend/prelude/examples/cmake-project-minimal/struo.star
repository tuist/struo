cmake_project(
    name = "CMakeProject",
    srcs = ["CMakeLists.txt", "include/**/*.h", "src/**/*.c"],
    build_targets = ["greeting"],
    build_type = "Release",
    generator = "Ninja",
    hdrs = ["include/greeting.h"],
    includes = ["include"],
    products = ["{static_prefix}greeting{static_suffix}"],
    source_dir = ".",
)

cmake_workspace(
    name = "CMakeGraph",
    srcs = ["CMakeLists.txt", "cmake-snapshot.json"],
    build_type = "Release",
    exports = ["greeting"],
    generator = "Ninja",
    resolver_inputs = ["CMakeLists.txt", "cmake-snapshot.json"],
    snapshot = "cmake-snapshot.json",
    source_dir = ".",
)
