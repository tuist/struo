cmake_test(
    name = "CMakeTests",
    srcs = ["CMakeLists.txt", "*.c"],
    configure_args = ["-DCMAKE_C_COMPILER=clang"],
    coverage_per_test = True,
    coverage_sources = ["product.c", "unused.c"],
    llvm_cov = "llvm-cov-18",
    llvm_profdata = "llvm-profdata-18",
)
