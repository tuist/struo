react_native_dependencies(
    name = "Dependencies",
    srcs = [
        "package.json",
        "package-lock.json",
        "apps/mobile/package.json",
        "packages/theme/package.json",
        "packages/theme/theme.js",
        "vendor/*.tgz",
    ],
    member = "apps/mobile",
    package_json = "package.json",
)
