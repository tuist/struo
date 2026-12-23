xcode_package_catalog(
    name = "catalog",
    deps = ["./Hello"],
)

apple_library(
    name = "Hello",
    srcs = ["Hello.swift"],
    minimum_os = "13.0",
    platform = "macos",
)
