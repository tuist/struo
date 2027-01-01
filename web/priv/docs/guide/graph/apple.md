# Apple Apps and Libraries

Build Apple apps and libraries on a Mac with Xcode and reuse unchanged parts on later builds. Struo can read an existing [Xcode project or workspace](/guide/graph/apple/xcode) or [Swift package](/guide/graph/swift-packages). You can also describe your app in `struo.star` without creating an Xcode project.

::: cards
- checkup_list [Build an Apple app](/reference/prelude/apple_application): Check whether Struo can use your existing project before adding a build description.

  Help me build an Apple app with Struo. Read https://struo.run/docs-markdown/guide/graph/apple for the exact steps. If this project already has an Xcode project or Swift package, explain the existing-project option before adding declarations.

  Use a local sample or existing sources and check the host prerequisites. Build one app target twice, show its bundle path and cache results, and run its tests only on a supported host. Report anything you couldn't verify.

  Keep edits local and preserve the existing build. Do not change signing credentials, install runtimes, publish, deploy, push, or change shared infrastructure without my approval. Show the diff.
:::

<!-- reference -->

## Start from an existing project

If you have an `.xcodeproj`, `.xcworkspace` or `Package.swift`, you can try Struo without writing a `struo.star`. The example below starts from Swift source files instead.

## Prerequisites

You need a Mac with Xcode. Check that its Swift compiler is selected:

```sh
xcrun --find swiftc
```

To run an iOS app, also install an iOS Simulator runtime in Xcode. Without a
Mac, you can build iOS apps but not run or test them. See
[Build iOS Applications on Linux](/guide/graph/apple/linux).

## Declare targets

In an empty directory, save a small SwiftUI app as
`apps/Hello/Sources/HelloApp.swift`:

```swift
import SwiftUI

@main
struct HelloApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}

struct ContentView: View {
    var body: some View {
        Text("Hello, world!")
            .padding()
    }
}
```

Describe it in a `struo.star` next to `apps`:

```starlark
def apps_Hello():
    apple_application(
        name = "Hello",
        srcs = ["Sources/**/*.swift"],
        bundle_id = "dev.struo.Hello",
        families = ["iphone"],
        minimum_os = "17.0",
        platform = "ios",
    )

directory("apps/Hello", apps_Hello)
```

This is one [target](/guide/concepts#target), a named part of the project that
you can build or run. List it:

```sh
struo query targets
```

```text
targets:
  apps/Hello/Hello (apple_application) [build, run, artifact]
```

A target's full name is its directory followed by its `name`. The words in
brackets are the commands it accepts.

### Build and run

```sh
struo build apps/Hello/Hello
struo run --visible apps/Hello/Hello
```

The app is written to `.struo/out/apps/Hello/Hello/Hello.app`. Build it again
without changing anything and Struo reports a cache hit.

`struo run` installs the app in an iOS Simulator and opens it, every time you
call it. It uses a simulator you already have when one fits, and creates one
otherwise. Leave out `--visible` to keep the Simulator window in the background.

`struo run` can't launch an app on an iPhone or iPad. To make a build you can
install yourself, see
[development signing](/reference/prelude/apple_application#development-signing).

### Add a library

Put code you want to share or test in a library. Create
`apps/Hello/AppCore/Greeting.swift`:

```swift
public func greeting() -> String {
    "Hello from AppCore"
}
```

Add the library to the `apps_Hello` function in `struo.star`:

```starlark
    apple_library(
        name = "AppCore",
        srcs = ["AppCore/**/*.swift"],
        platform = "ios",
        minimum_os = "17.0",
    )
```

Then make the app depend on it by adding `deps` below the `srcs` line of
`Hello`:

```starlark
deps = ["./AppCore"],
```

`./AppCore` means the target `AppCore` in the same directory. Add
`import AppCore` to `HelloApp.swift`, replace `"Hello, world!"` with
`greeting()`, and build the app. Struo builds the library first.

### Add a test target

Create `apps/Hello/Tests/GreetingTests.swift`:

```swift
import AppCore
import Testing

@Test func greets() {
    #expect(greeting() == "Hello from AppCore")
}
```

Add the tests to the same function:

```starlark
    apple_test_bundle(
        name = "AppCoreTests",
        srcs = ["Tests/**/*.swift"],
        deps = ["./AppCore"],
        platform = "ios",
        minimum_os = "17.0",
        swift_testing = True,
    )
```

Run one test target by name, or every test in the workspace:

```sh
struo test apps/Hello/AppCoreTests
struo test
```

`swift_testing = True` is for tests that use Swift Testing. Leave it out for
XCTest. iOS tests run in a simulator and macOS tests run on your Mac. Tests that
need a physical device have to run in Xcode.

## Manage dependencies

Add these to `deps` the same way as your own library:

- [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import) for a
  prebuilt XCFramework.
- [`apple_artifact_bundle_import`](/reference/prelude/apple_artifact_bundle_import)
  for a prebuilt static library in an artifact bundle.
- [`rust_mobile_library`](/reference/prelude/rust_mobile_library) for Rust code.
- [`kotlin_apple_framework`](/reference/prelude/kotlin_apple_framework) for
  Kotlin code.

Link a framework that ships with the system, such as WebKit, by naming it in
`apple_application`:

```starlark
sdk_frameworks = ["WebKit"],
```

If your app needs Swift packages, start from an
[Xcode project](/guide/graph/apple/xcode) or a
[Swift package](/guide/graph/swift-packages). Struo reads the package
dependencies from there.

## Choose values by configuration

Use `select` when a setting differs between platforms. This library links UIKit
on iOS and AppKit on macOS:

```starlark
sdk_frameworks = select({"ios": ["UIKit"], "macos": ["AppKit"]}),
```

You can select on a platform, an architecture, `simulator`, `device`,
`mac_catalyst`, a combination such as `ios:simulator`, or `default`. When several
match, the most specific one wins.

The settings that decide the platform can't use `select` themselves. These are
`platform`, `sdk_variant`, `archs`, and `mac_catalyst`. See
[Configurations](/guide/graph/configuration) to change the configuration
from the command line.

## macOS applications and distribution

This macOS app shows the text of a file that it includes. Save both in an empty
directory:

`Sources/HelloApp.swift`:

```swift
import SwiftUI

@main
struct HelloApp: App {
    var body: some Scene {
        WindowGroup {
            Text(greeting)
                .padding()
        }
    }

    private var greeting: String {
        guard let url = Bundle.main.url(forResource: "greeting", withExtension: "txt"),
              let text = try? String(contentsOf: url, encoding: .utf8) else {
            return "Greeting resource is missing"
        }
        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
```

`Resources/greeting.txt`:

```text
Hello from a macOS bundle!
```

List the file in `resources`, and the app can read it through `Bundle.main`:

```starlark
apple_application(
    name = "Hello",
    srcs = ["Sources/**/*.swift"],
    bundle_id = "dev.struo.Hello",
    minimum_os = "14.0",
    platform = "macos",
    resources = ["Resources/greeting.txt"],
    sdk_frameworks = ["SwiftUI"],
)
```

Build the app and open it on your Mac:

```sh
struo build Hello
struo run Hello
```

### Keep release credentials outside cached builds

`struo build` signs the app for use on your own Mac. To give it to other people,
sign a copy with your Developer ID certificate and have Apple notarize it. Do
this in an ordinary shell script after the build, not in a Struo target or a
`struo exec` script. Struo stores what its actions read and write, and your
signing key must not end up there.

Follow these rules in the release job:

- Keep private keys, passwords, provisioning profiles, and notary credentials
  outside the workspace.
- Import the certificate into a separate keychain and store the notary
  credentials there as a `notarytool` profile. Don't change the default keychain.
- Turn off shell tracing, and delete the keychain even when the job fails.
- Never sign, edit, or staple the app inside `.struo/out`. Work on a copy.

The script below signs and notarizes this app. Set `DEVELOPER_ID_SHA1` to the
certificate fingerprint, `SIGNING_KEYCHAIN` to the keychain path, and
`NOTARY_PROFILE` to the profile name. None of these is a password. It writes
`dist/Hello-macos.zip` only after Apple accepts the app and the local checks
pass:

```sh
#!/bin/sh
set -eu
umask 077
: "${DEVELOPER_ID_SHA1:?Select a Developer ID Application certificate}"
: "${SIGNING_KEYCHAIN:?Provide an isolated signing keychain}"
: "${NOTARY_PROFILE:?Provide a notarytool credential profile}"
test ! -e dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
app="$work/Hello.app"
ditto .struo/out/Hello/Hello.app "$app"
codesign --force --sign "$DEVELOPER_ID_SHA1" --keychain "$SIGNING_KEYCHAIN" \
  --options runtime --timestamp "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$work/submission.zip"
xcrun notarytool submit "$work/submission.zip" --wait \
  --keychain "$SIGNING_KEYCHAIN" --keychain-profile "$NOTARY_PROFILE" \
  --output-format json > "$work/notarization.json"
test "$(plutil -extract status raw -o - "$work/notarization.json")" = Accepted
xcrun stapler staple "$app"
xcrun stapler validate "$app"
codesign --verify --deep --strict "$app"
spctl --assess --type execute "$app"
mkdir dist
ditto -c -k --sequesterRsrc --keepParent "$app" dist/Hello-macos.zip
```

Make update signatures and checksums from this final ZIP, not from the one you
submitted to Apple.

This app contains a single program. If yours contains frameworks, helpers,
XPC services, or extensions, sign each of them first, from the inside out, with
its own entitlements, and sign the app last. Don't sign with `codesign --deep`.

If your app uses restricted capabilities such as push notifications, check that
the provisioning profile matches the team, app identifier, certificate, and
entitlements, and hasn't expired. The script doesn't do this. Don't remove
entitlements to make a check pass. Apple's
[code signing guidance](https://developer.apple.com/library/archive/technotes/tn2206/_index.html)
and [notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)
cover both cases.

## Explicit modules and dependency checks

Struo can report an import that works only by accident, because some other target
happens to depend on that module. Turn on both settings:

```starlark
apple_library(
    name = "Core",
    srcs = ["Sources/Core/**/*.swift"],
    deps = ["./Models"],
    platform = "macos",
    explicit_modules = True,
    dependency_check = "error",
)
```

`dependency_check = "error"` fails the build when a source file imports a
workspace module that isn't in the target's `deps`. The error names the target,
the module, and the line to add. System modules are exempt.

`explicit_modules = true` is required for the check. It also builds each imported
module once and shares it between targets. You can use it on its own. Both
settings are off by default, and both work on Swift macros, frameworks, apps,
executables, and test bundles. For a whole Xcode project or Swift package, set
them on its [`xcode_workspace`](/reference/prelude/xcode_workspace) or
[`swift_package_workspace`](/reference/prelude/swift_package_workspace) target.
Struo also follows `SWIFT_ENABLE_EXPLICIT_MODULES = YES` in an Xcode project.

This is not a downloadable hermetic Apple toolchain, one that brings its own compiler
and SDK. You still need Xcode, or the Darwin SDK on Linux. If the build says your
compiler isn't supported, or rejects a header or interface outside the workspace,
move that file into the workspace or turn `explicit_modules` off for the target.

## Create a device-specific size-analysis archive

Size-analysis services can report misleading numbers for an app built for every
device. Sentry, for example, [recommends thinning the app for one device before
upload](https://docs.sentry.io/platforms/apple/guides/ios/size-analysis/#app-thinning).

Add a device build of the app, and a package for the device you want to measure:

```starlark
apple_application(
    name = "HelloDevice",
    srcs = ["Sources/**/*.swift"],
    deps = ["./AppCoreDevice"],
    platform = "ios",
    sdk_variant = "device",
    bundle_id = "dev.struo.Hello",
    minimum_os = "17.0",
    families = ["iphone"],
)

apple_library(
    name = "AppCoreDevice",
    srcs = ["AppCore/**/*.swift"],
    platform = "ios",
    sdk_variant = "device",
    minimum_os = "17.0",
    module_name = "AppCore",
)

apple_thinned_package(
    name = "HelloSizeAnalysis",
    deps = ["./HelloDevice"],
    device_model = "iPhone17,1",
)
```

```sh
struo build apps/Hello/HelloSizeAnalysis
```

The build writes one or more `.ipa` files and a list that says which device each
is for. Add one `apple_thinned_package` for each device model. You can't install
these files on a device. The
[reference](/reference/prelude/apple_thinned_package) lists every output.

## Target kinds

- [`apple_application`](/reference/prelude/apple_application)
- [`apple_library`](/reference/prelude/apple_library)
- [`apple_framework`](/reference/prelude/apple_framework)
- [`apple_executable`](/reference/prelude/apple_executable)
- [`apple_test_bundle`](/reference/prelude/apple_test_bundle)
- [`apple_resource_bundle`](/reference/prelude/apple_resource_bundle)
- [`apple_thinned_package`](/reference/prelude/apple_thinned_package)
- [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import)
- [`apple_artifact_bundle_import`](/reference/prelude/apple_artifact_bundle_import)
- [`swift_macro`](/reference/prelude/swift_macro)

## Next steps

- [Run Tests](/guide/graph/testing): find out why a test failed, or run a single
  one.
- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's builds.
- [Share code across mobile platforms](/guide/graph/ecosystems#share-code-across-mobile-platforms):
  use the same code in an Android app.
