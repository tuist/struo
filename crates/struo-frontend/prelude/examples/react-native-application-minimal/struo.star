javascript_build(
    name = "Library",
    srcs = ["library.ts"],
    deps = ["./Dependencies"],
    outputs = ["lib"],
    script = "build:library",
)

react_native_dependencies(
    name = "Dependencies",
    srcs = ["package.json", "package-lock.json", "react-native-modules.json"],
    lockfile = "package-lock.json",
    modules_snapshot = "react-native-modules.json",
    package_json = "package.json",
    resolver_inputs = ["package.json", "package-lock.json", "react-native-modules.json"],
)

react_native_autolinking(
    name = "Autolinking",
    srcs = ["package.json", "package-lock.json", "app.json"],
    deps = ["./Dependencies"],
)

react_native_codegen(
    name = "CodegenApple",
    srcs = ["package.json", "package-lock.json", "app.json"],
    deps = ["./Dependencies"],
    platform = "ios",
)

react_native_codegen(
    name = "CodegenAndroid",
    srcs = ["package.json", "package-lock.json", "app.json"],
    deps = ["./Dependencies"],
    platform = "android",
)

react_native_bundle(
    name = "AppleBundle",
    srcs = ["index.js", "App.tsx", "app.json", "babel.config.js", "metro.config.js"],
    deps = ["./Dependencies"],
    dev = False,
    entry = "index.js",
    hermes = True,
    metro_config = "metro.config.js",
    minify = True,
    platform = "ios",
)

react_native_bundle(
    name = "AndroidBundle",
    srcs = ["index.js", "App.tsx", "app.json", "babel.config.js", "metro.config.js"],
    deps = ["./Dependencies"],
    dev = False,
    entry = "index.js",
    hermes = True,
    metro_config = "metro.config.js",
    minify = True,
    platform = "android",
)

react_native_apple_application(
    name = "StruoBaseline",
    srcs = [
        "Gemfile",
        "Gemfile.lock",
        "package.json",
        "package-lock.json",
        "app.json",
        "ios/**/*",
    ],
    deps = ["./Dependencies", "./Autolinking", "./CodegenApple", "./AppleBundle"],
    allow_network = True,
    bundle_id = "org.reactjs.native.example.StruoBaseline",
    configuration = "Debug",
    native_root = "ios",
    product_name = "StruoBaseline",
    scheme = "StruoBaseline",
    workspace = "StruoBaseline.xcworkspace",
)

react_native_android_application(
    name = "StruoBaselineAndroid",
    srcs = ["package.json", "package-lock.json", "app.json", "android/**/*"],
    deps = ["./Dependencies", "./Autolinking", "./CodegenAndroid", "./AndroidBundle"],
    allow_network = True,
    application_id = "com.struobaseline",
    architectures = ["arm64-v8a"],
    configuration = "debug",
    launch_activity = ".MainActivity",
    module = "app",
    native_root = "android",
)

react_native_metro(
    name = "Metro",
    srcs = ["index.js", "App.tsx", "app.json", "babel.config.js", "metro.config.js"],
    deps = ["./Dependencies"],
    host = "127.0.0.1",
    metro_config = "metro.config.js",
    port = 8081,
)

workspace(
    projects = [".", "ios"],
)
