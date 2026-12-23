c_library(
    name = "native_math",
    srcs = ["src/*.c"],
    hdrs = ["include/native_math.h"],
    includes = ["include"],
)
