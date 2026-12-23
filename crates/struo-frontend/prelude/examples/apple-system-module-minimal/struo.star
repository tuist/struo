apple_system_module(
    name = "ExampleSystem",
    srcs = ["System/module.modulemap", "System/Example.h"],
    headers = ["System/Example.h"],
    modulemap = "System/module.modulemap",
)

apple_library(
    name = "Consumer",
    srcs = ["Sources/Consumer.swift"],
    deps = ["./ExampleSystem"],
    minimum_os = "13.0",
    platform = "macos",
)
