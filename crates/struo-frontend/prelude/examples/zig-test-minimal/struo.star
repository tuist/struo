zig_test(
    name = "math_tests",
    srcs = ["src/**/*.zig"],
    labels = ["unit"],
    main = "src/math_test.zig",
)
