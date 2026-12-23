c_library(
    name = "native_math",
    srcs = ["src/*.c"],
    hdrs = ["include/native_math.h"],
    includes = ["include"],
)

zig_c_library(
    name = "native_math_zig",
    deps = ["./native_math"],
    import_name = "native_math",
)
