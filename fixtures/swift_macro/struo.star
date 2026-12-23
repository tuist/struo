def apps_macos():
    apple_library(
        name = "Consumer",
        srcs = ["Consumer/Sources/*.swift"],
        deps = ["macros/Stringify"],
        minimum_os = "13.0",
        platform = "macos",
        sdk_variant = "device",
    )

directory("apps/macos", apps_macos)

def macros_targets():
    swift_macro(
        name = "Stringify",
        srcs = ["Stringify/Sources/*.swift"],
        minimum_os = "13.0",
    )

directory("macros", macros_targets)
