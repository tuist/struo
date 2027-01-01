# Find Your Project Type

Before you write a build file, check what Struo can build and test from the files you have. For example, you can build a Rust package from its `Cargo.toml`.

See [which projects Struo reads](#projects-struo-reads-without-new-files) and
[which ones you describe yourself](#projects-you-describe-in-struostar).
You can always start with [one script](/guide/scripted/).

::: cards
- checkup_list [Find a starting point](/reference/cli/query/targets): List what you can build now and what you need to set up first.

  Find the smallest safe way to try Struo in this repository. Read https://struo.run/docs-markdown/guide/graph/ecosystems for the exact steps and supported project files. Inspect the root and any explicitly declared project directories without adding configuration yet.

  Identify the project type and check its guide for prerequisites and how to list targets. Review project scripts and plugins before running project code. Ask before running Swift build-tool plugins, which can read my environment variables. Build only if discovery requires it. Report target names and supported commands, or the exact reason discovery failed. If declarations are needed, propose one small target before editing.

  Keep changes local and preserve the native build. Ask before installations, downloads, or running scripts with external side effects. Do not push, publish, deploy, or change shared infrastructure.
:::

<!-- reference -->

## Try your project first

To see what you can build or test without writing a `struo.star`, find your
project in the table below and check its prerequisites. Some projects run code
even to list targets, so review scripts and plugins first. At the project root, try:

```sh
struo query targets
```

Some projects need a build to list their targets:

- For [Go](/guide/graph/go) and [Cargo projects with dependencies](/guide/graph/rust),
  run `struo build` before `struo query targets`.
- For [Swift packages](/guide/graph/swift-packages#build-or-test-one-target)
  and [Xcode projects that use them](/guide/graph/apple/xcode#list-the-targets),
  use `struo --format json build <target> --graph-inventory` instead of
  `struo query targets`. The guides show which target to name.

Finding a target doesn't mean Struo uses all your build settings. Some unsupported
settings stop the build. Others, such as unknown [Bazel flags](/guide/graph/bazel#change-flags),
are ignored. Compare the results with your usual build before switching.

## Projects Struo reads without new files

| Your project has | Explore |
| --- | --- |
| `Cargo.toml` | [Rust](/guide/graph/rust) |
| `go.mod` or `go.work` | [Go](/guide/graph/go) |
| `mix.exs` | [Elixir](/guide/graph/elixir) |
| `.xcodeproj` or `.xcworkspace` | [Xcode Projects](/guide/graph/apple/xcode) |
| `Package.swift` | [Swift Packages](/guide/graph/swift-packages) |
| `build.gradle` or `build.gradle.kts` for a single Java project | [Compile main Java sources](/reference/prelude/gradle_workspace) |
| `CMakeLists.txt` | [CMake](/guide/graph/cmake) |
| `workspace.blood` or `package.blood` | [Blood](/guide/graph/blood) |
| `nx.json` | [Nx](/guide/graph/nx) |
| `turbo.json` or `turbo.jsonc` | [Turborepo](/guide/graph/turborepo) |
| `pnpm-workspace.yaml` | [JavaScript and TypeScript](/guide/graph/javascript) |
| `package.json` with `react-native-builder-bob` and a `bob build` script | [React Native libraries](/guide/graph/react-native#build-a-bob-library-without-a-struo-manifest) |
| `Dockerfile` | [Container Images](/guide/graph/containers) |
| `MODULE.bazel`, `WORKSPACE` or `WORKSPACE.bazel` | [Bazel](/guide/graph/bazel) |

Struo also reads the [GitHub Actions workflows](/reference/prelude/github_workflows) in
`.github/workflows`, and `struo run` runs them on your computer.

### Name projects in subdirectories

Struo looks for these files in the directory of your `struo.star`, or where you run
it when there is none. To build projects that live in subdirectories too, list them in
the `struo.star` at the root of your repository:

```starlark
workspace(projects = [".", "ios", "services/*"])
```

`.` is the root itself, and `services/*` stands for every directory in `services`.
The targets of a project then start with its directory, as in `services/api/image`.
You don't need this for packages that a project already lists, such as the members of
a Cargo workspace.

## Projects you describe in `struo.star`

| Language | Explore |
| --- | --- |
| JavaScript and TypeScript with npm, Yarn, or Bun | [JavaScript and TypeScript](/guide/graph/javascript) |
| Python tests | [`pytest_test`](/reference/prelude/pytest_test) |
| Ruby tests | [`rspec_test`](/reference/prelude/rspec_test) and [`minitest_test`](/reference/prelude/minitest_test) |
| Kotlin and Java | [Kotlin](/guide/graph/kotlin) |
| Android apps | [Android](/guide/graph/android) |
| Apple apps without an Xcode project | [Apple](/guide/graph/apple) |
| React Native apps | [React Native](/guide/graph/react-native) |
| C and C++ | [C and C++](/guide/graph/c) |
| Zig | [Zig](/guide/graph/zig) |

## Anything else

If your language isn't listed, you can still reuse its results. Wrap the command
you run today in a [script](/guide/scripted/) with its inputs and outputs. You can
also [write your own target kind](/guide/graph/starlark#write-your-own-target-kind).

## Move a project one step at a time

You don't have to move everything at once:

1. Pick something you run often that always gives the same result for the same
   files.
2. Build it twice with Struo and check which steps it reuses.
3. Change one file and check which steps run again.
4. [Share the results](/guide/ci), then pick the next thing.

Everything you haven't moved keeps working with your current tools.

## Resolve third-party dependencies in the graph

For most project types, Struo reads your lockfile and downloads the packages
itself, so a package it already has isn't downloaded twice. Your build never
changes the lockfile.

When you add or upgrade a dependency, do it the way you do today, for example
with `cargo add` or `go get`. The page for your project type says what Struo
needs.

## Share code across mobile platforms

Three target kinds let Apple and Android apps use the same code:

- [`rust_mobile_library`](/reference/prelude/rust_mobile_library) builds a Rust
  library for either platform.
- [`kotlin_apple_framework`](/reference/prelude/kotlin_apple_framework) builds
  Kotlin code for an Apple app.
- [`swift_android_library`](/reference/prelude/swift_android_library) builds
  Swift code for an Android app.

Get each app building without the shared code first. Problems are much easier to
tell apart that way.

## Report a native graph that loads wrong

If Struo fails to read your project, or its targets don't match your usual
build, export a smaller copy that shows the problem:

```sh
struo query graph-repro
```

The export can contain private details, such as server names. Struo removes
credentials it recognizes but keeps project files, lockfiles and parts of some
source files, such as Swift imports. Review `workspace/`, `repro.json` and
`ISSUE.md` in `.struo/graph-repro/` before sharing anything.

Opening the printed link sends the draft title and description to GitHub.
If the draft contains private details, start a new issue by hand instead.
Describe what your usual build does differently. Attach `graph-repro.tar.gz`
only if the archive is safe to share.

## Next steps

- [Graph](/guide/graph/): how targets work, and how to declare one.
- [Run Tests](/guide/graph/testing): run tests and read the results.
- [Target kinds](/reference/prelude/): every kind, with its settings and
  examples.
