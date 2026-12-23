def macros():
    swift_macro(
        name = "Stringify",
        srcs = ["Stringify/Sources/*.swift"],
        minimum_os = "13.0",
    )

directory("macros", macros)
