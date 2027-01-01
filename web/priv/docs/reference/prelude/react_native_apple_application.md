# `react_native_apple_application`

A `react_native_apple_application` builds the iOS app of a React Native project with CocoaPods
and Xcode, and starts it in the
[iOS Simulator](https://developer.apple.com/documentation/xcode/running-your-app-in-simulator-or-on-a-device).
Declare one for each iOS app. It needs macOS with Xcode, and Ruby with Bundler.

## Example

```starlark
react_native_apple_application(
    name = "App",
    srcs = ["Gemfile", "Gemfile.lock", "package.json", "package-lock.json", "app.json", "ios/**/*"],
    deps = ["./Dependencies", "./Autolinking", "./CodegenApple", "./AppleBundle"],
    allow_network = True,
    bundle_id = "com.example.app",
)
```

`struo build App` builds the app, and `struo run App` starts it on the booted simulator. The
[React Native guide](/guide/graph/react-native) shows the whole project.

Print the complete starter, with its source files:

```sh
struo query example react_native_apple_application react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bundle_id` | string | yes |  | Bundle identifier of the app |
| `product_name` | string | no | target name | Product name |
| `native_root` | string | no | `ios` | Package-relative directory of the iOS project |
| `workspace` | string | no | `<product_name>.xcworkspace` | Workspace file name |
| `scheme` | string | no | `product_name` | Xcode scheme |
| `configuration` | string | no | `Debug` | Xcode build configuration |
| `sdk` | string | no | `iphonesimulator` | `iphonesimulator` or `iphoneos` |
| `simulator` | string | no | `booted` | Simulator that `struo run` uses |
| `exclude_srcs` | list&lt;string&gt; | no | `[]` | More patterns to leave out when Struo copies the project |
| `node` | string | no | `node` | Node.js command |
| `bundle` | string | no | `bundle` | Bundler command |
| `xcodebuild` | string | no | `xcodebuild` | Xcode build command |
| `allow_network` | bool | no | `false` | Let Bundler and CocoaPods download missing dependencies |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `react_native_dependency_set`, `react_native_codegen`, `react_native_autolinking`, `react_native_bundle` | React Native packages, generated sources, module discovery, and optional release bundles |

## Providers and verbs

The target emits `react_native_apple_application`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `default`, `app`, `logs` |  |
| `run` | `default` | `app` |

## Build and run

Struo copies the native project, installs its locked Ruby dependencies, runs
[CocoaPods](https://cocoapods.org/) in deployment mode, and builds the workspace with Xcode. The
[New Architecture](https://reactnative.dev/architecture/landing-page), native module
autolinking, Codegen, and Hermes work. Directories that CocoaPods and Xcode generate are not
copied.

Simulator builds are not code signed. Device builds use the signing settings of your Xcode
project, and Struo can build but not start them.

For a configuration other than debug, Struo copies the JavaScript sources of the matching Apple
[`react_native_bundle`](/reference/prelude/react_native_bundle) before Xcode's own bundling
phase runs. `struo run` installs and starts the app every time and caches none of it.
