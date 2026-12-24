apple_system_module(
    name = "ProbeC",
    srcs = ["C/*"],
    headers = ["C/Probe.h"],
    modulemap = "C/module.modulemap",
)

apple_library(
    name = "MixedDeployment",
    srcs = ["Main.swift", "Legacy.swiftinterface"],
    deps = ["ProbeC"],
    archs = ["arm64"],
    explicit_modules = True,
    minimum_os = "18.0",
    platform = "ios",
    sdk_variant = "simulator",
    swift_flags = ["-I", "."],
)
