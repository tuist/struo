# React Native Apps

Keep Fast Refresh for day-to-day edits. When you need a full build, Struo can reuse unchanged steps such as installing packages or bundling JavaScript.

If you build a library with Bob, Struo can read its `package.json`. For an app, describe the iOS or Android build in `struo.star`.

::: cards
- checkup_list [Try a React Native build](/reference/prelude/react_native_workspace): Build a library or one version of your app twice and compare the steps.

  Help me try Struo on this React Native project. Read https://struo.run/docs-markdown/guide/graph/react-native for the exact steps. Determine whether it is a Bob library or an app, check the lockfile and platform prerequisites, and choose the smallest supported build.

  Review package and native setup scripts before running them. Build twice and report output paths and reused install, bundle, or native steps. Run an existing safe test target if available. Do not claim an app was tested from a successful JavaScript export alone.

  Keep changes local and preserve the native workflow. Ask before downloads, dependency installation, or device use. Do not alter signing credentials, publish, deploy, push, or change shared infrastructure. Report the diff and missing verification.
:::

<!-- reference -->

## Prerequisites

You need Node.js and a project with a lockfile from npm, pnpm, Yarn, or Bun. What
else you need depends on what you build:

| To build | You need |
| --- | --- |
| A library or a JavaScript bundle | Any computer with Node.js |
| An iOS app | A Mac with Xcode, and Bundler for CocoaPods. To run it, a booted iOS Simulator |
| An Android app | A Java Development Kit and the Android SDK, with `ANDROID_HOME` set. To run it, a connected device or emulator |

You don't need Docker. The first build of an app can download CocoaPods sources,
Gradle, and Android libraries.

## Start from an existing project

Struo reads a library that uses
[Bob](https://callstack.github.io/react-native-builder-bob/build) without a
`struo.star`. For an app, continue with [Declare targets](#declare-targets).

### Build a Bob library without a Struo manifest

Your `package.json` needs a `react-native-builder-bob` section and a `prepack` or
`build` script that is exactly `bob build`. List what Struo can build and build the
library:

```sh
struo query targets --kind javascript_build
struo build library
```

```text
targets:
  library (javascript_build) [build]
```

Struo downloads the packages in your lockfile and runs your script. Run the same
command again and it reports a cache hit. The list leaves out the packages, which
are [targets](/guide/concepts#target) too.

If the repository contains example apps that use Expo with an `app.json`, this
command builds the library and exports their JavaScript and assets:

```sh
struo build react-native
```

It doesn't build the native apps.

### Test the library

If your `test` script is `jest` and its settings are in `package.json`, install your
packages and run the tests:

```sh
npm install
struo test jest
```

If you changed which files Jest finds, with settings such as `testMatch` or
`roots`, declare a [`jest_test`](/reference/prelude/jest_test) target instead.

## Declare targets

### Describe an app

Start from an app that has its `ios` and `android` directories, such as one created
with the React Native Community command-line tool. If you use Expo without them, run
`npx expo prebuild` first.

Save this as `struo.star` next to your `package.json`. Replace `StruoBaseline` and
the identifiers with those of your app, and `package-lock.json` with your lockfile:

```starlark
react_native_dependencies(
    name = "Dependencies",
    srcs = ["package.json", "package-lock.json"],
    lockfile = "package-lock.json",
    package_json = "package.json",
    resolver_inputs = ["package.json", "package-lock.json"],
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
```

| Target | What it is |
| --- | --- |
| `Dependencies` | The packages from the lockfile |
| `StruoBaseline` | The iOS app |
| `StruoBaselineAndroid` | The Android app |
| `AppleBundle`, `AndroidBundle` | Release JavaScript bundles |
| `Metro` | The development server |

Leave out the targets of a platform you don't build. Without iOS, or on a computer
without Xcode, remove `"ios"` from `projects` too, because Struo needs Xcode to read
that directory.

### Build the applications

```sh
struo build StruoBaseline
struo build StruoBaselineAndroid
```

Struo installs the packages, then runs CocoaPods and Xcode, or Gradle. Build again
without changing anything and Struo reports a cache hit. In a debug app, editing
JavaScript or TypeScript doesn't start a native build. In a release app it does,
because the app contains the code.

### Develop with Fast Refresh

Start [Metro](https://metrobundler.dev/) in one terminal and leave it running:

```sh
struo run Metro
```

In another terminal, open the app on the booted simulator or the connected Android
device:

```sh
struo run StruoBaseline
struo run StruoBaselineAndroid
```

Edit `App.tsx` and the app updates. If several Android devices are connected, set
`adb_serial` on the Android target. `struo run` doesn't install apps on an iPhone or
iPad.

Metro watches your app and its installed packages. If your app imports code from
another directory, add that directory to `watchFolders` in your Metro
configuration.

### Build release bundles

```sh
struo build AppleBundle
struo build AndroidBundle
```

Each one writes the bundle as Hermes bytecode, with a source map.

## Manage dependencies

### Use your lockfile

Struo reads `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, or `bun.lock` and
installs the packages itself. Keep adding and updating packages with your package
manager. Struo never changes the lockfile.

Put registry settings in the `.npmrc` at the root, without passwords or tokens.
Struo stores what it reads in the cache, which your team may share, so it can't
use registries that need a login.

Struo stops with an error when a project uses patched packages, or packages that
come from a local directory or Git. Packages that compile native code while
installing can fail too. The
[`react_native_dependencies` reference](/reference/prelude/react_native_dependencies)
lists what is supported. Read it before you move a large app.

Install scripts run only for packages you allow in your package manager's settings.
They run on every install and without network access, so a script that downloads
something fails.

### Monorepos

When the app uses other packages in the same repository, declare the dependencies
at the root, next to the lockfile, and name the app in `member`. For this layout:

```text
package.json                 # "workspaces": ["apps/*", "packages/*"]
package-lock.json
apps/mobile/package.json     # depends on "@acme/theme"
packages/theme/package.json
packages/theme/theme.js
```

Put this in `struo.star`:

```starlark
react_native_dependencies(
    name = "Dependencies",
    srcs = [
        "package.json",
        "package-lock.json",
        "apps/mobile/package.json",
        "packages/theme/package.json",
        "packages/theme/theme.js",
    ],
    member = "apps/mobile",
    resolver_inputs = ["package.json", "package-lock.json"],
)
```

List the source files the app uses from the other packages in `srcs`. With pnpm,
commit `pnpm-workspace.yaml` too.

#### Troubleshooting

| Error | Fix |
| --- | --- |
| `Workspace dependency "@acme/theme" not found` | Declare the target for the directory that holds the lockfile. |
| `resolves outside its owner package` | Move the target out of the app's `directory(...)` to the top level of `struo.star`. |
| Unknown React Native workspace member | Set `member` to the directory of a workspace package. |

## Build libraries and Expo exports

To run any other build script from your `package.json`, declare a
`javascript_build`:

```starlark
javascript_build(
    name = "Library",
    srcs = ["src/**/*", "scripts/**/*", "tsconfig*.json", "babel.config.js"],
    deps = ["./Dependencies"],
    script = "prepack",
    outputs = ["lib"],
)
```

List every file the script reads in `srcs`, and what it writes in `outputs`. Struo
keeps only the outputs.

For an Expo app in `example/`, use the `expo` command instead of a script:

```starlark
command = "expo",
package_dir = "example",
args = ["export", "--platform", "all", "--no-bytecode", "--output-dir", "dist"],
outputs = ["example/dist"],
```

`outputs` are relative to the root of the workspace, not to `package_dir`. Keep
`--no-bytecode` unless you have checked that two exports are identical, because
some Expo versions put random names in the bytecode. An export contains JavaScript
and assets, not an app you can install.

## Inspect native modules

Two of the kinds in that `struo.star` show what React Native generates:

- [`react_native_autolinking`](/reference/prelude/react_native_autolinking) lists
  the native modules in your packages.
- [`react_native_codegen`](/reference/prelude/react_native_codegen) writes the
  generated native interfaces.

Use them to find out why a module is missing. CocoaPods and Gradle still generate
the files that go into the app.

If your native projects write generated files to other directories than the usual
ones, list them in `exclude_srcs` on the app target. Otherwise they can cause extra
builds.

## Target kinds

- [`react_native_dependencies`](/reference/prelude/react_native_dependencies)
- [`react_native_apple_application`](/reference/prelude/react_native_apple_application)
- [`react_native_android_application`](/reference/prelude/react_native_android_application)
- [`react_native_bundle`](/reference/prelude/react_native_bundle)
- [`react_native_metro`](/reference/prelude/react_native_metro)
- [`react_native_autolinking`](/reference/prelude/react_native_autolinking)
- [`react_native_codegen`](/reference/prelude/react_native_codegen)
- [`react_native_module`](/reference/prelude/react_native_module)
- [`javascript_build`](/reference/prelude/javascript_build)

## Next steps

- [JavaScript and TypeScript](/guide/graph/javascript): run your app's tests and
  other checks.
- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's builds.
- [Share code across mobile platforms](/guide/graph/ecosystems#share-code-across-mobile-platforms):
  use Rust, Swift, or Kotlin code in both apps.
