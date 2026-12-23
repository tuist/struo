apple_system_module(
    name = "NativeValue",
    srcs = ["Sources/NativeValue/include/*"],
    headers = ["Sources/NativeValue/include/NativeValue.h"],
    modulemap = "Sources/NativeValue/include/module.modulemap",
)

apple_library(
    name = "Left",
    srcs = ["Sources/Left/*.swift"],
    deps = ["NativeValue"],
    dependency_check = "error",
    explicit_modules = True,
    exported_deps = ["NativeValue"],
    platform = "macos",
)

apple_library(
    name = "Right",
    srcs = ["Sources/Right/*.swift"],
    deps = ["NativeValue"],
    dependency_check = "error",
    explicit_modules = True,
    exported_deps = ["NativeValue"],
    platform = "macos",
)

apple_executable(
    name = "Main",
    srcs = ["Sources/Main/*.swift"],
    deps = ["Left", "Right"],
    dependency_check = "error",
    explicit_modules = True,
    platform = "macos",
)

swift_package_workspace(
    name = "native",
    srcs = ["Package.swift", "Sources/**/*"],
    dependency_check = "error",
    explicit_modules = True,
)

apple_library(
    name = "Bridged",
    srcs = ["Sources/Bridged/*.swift"],
    deps = ["NativeValue"],
    bridging_header = "Sources/Bridged/Bridge.h",
    dependency_check = "error",
    explicit_modules = True,
    platform = "macos",
)

apple_application(
    name = "TestableApp",
    srcs = ["Sources/TestableApp/*.swift"],
    bundle_id = "dev.struo.explicit.testable",
    enable_testing = True,
    explicit_modules = True,
    platform = "macos",
)

apple_library(
    name = "AppAccess",
    srcs = ["Sources/AppAccess/*.swift"],
    deps = ["TestableApp"],
    dependency_check = "error",
    explicit_modules = True,
    platform = "macos",
)

apple_framework(
    name = "Frame",
    srcs = ["Sources/Frame/*.swift"],
    bundle_id = "dev.struo.explicit.frame",
    explicit_modules = True,
    platform = "macos",
)

apple_library(
    name = "FrameAccess",
    srcs = ["Sources/FrameAccess/*.swift"],
    deps = ["Frame"],
    dependency_check = "error",
    explicit_modules = True,
    platform = "macos",
)

def MixedDeployment():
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

directory("MixedDeployment", MixedDeployment)
