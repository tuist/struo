toolchain(
    name = "xcode",
    components = ["macosx"],
    facts = "xcode.facts.json",
    family = "xcode",
    platforms = ["macos-arm64"],
    select = {"build": "27A1", "version": "27.0"},
)
