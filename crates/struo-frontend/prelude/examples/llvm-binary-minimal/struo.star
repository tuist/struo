c_library(
    name = "math",
    srcs = ["src/math.c"],
    hdrs = ["include/math.h"],
    includes = ["include"],
    llvm_ir_mode = "thin_lto",
    llvm_ir_partitions = 2,
)

llvm_binary(
    name = "app",
    srcs = ["src/main.c"],
    deps = ["math"],
    opt_level = "3",
    lto = "thin",
)
