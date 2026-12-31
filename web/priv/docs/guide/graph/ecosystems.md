# Find Your Project Type

Before you write a build file, check what Struo can build and test from the files you have. For example, you can build a Rust package from its `Cargo.toml`.

See [which projects Struo reads](#projects-struo-reads-without-new-files) and
[which ones you describe yourself](#projects-you-describe-in-struostar).
You can always start with [one script](/guide/scripted/).

::: cards
- checkup_list [Find a starting point](/reference/cli/query/targets): List what you can build now and what you need to set up first.

  Find the smallest safe way to try Struo in this repository. Read https://struo.run/docs-markdown/guide/graph/ecosystems for the exact steps and supported project files. Inspect the root and any explicitly declared project directories without adding configuration yet.

  Identify the project type and prerequisites. Review build scripts before running a local build, then list the targets Struo discovers. Report their names and supported commands, or the exact reason discovery failed. If declarations are needed, propose one small target before editing.

  Keep changes local and preserve the native build. Ask before installations, downloads, or running scripts with external side effects. Do not push, publish, deploy, or change shared infrastructure.
:::

<!-- reference -->

## Try your project first

Run these at the root of your project:

```sh
struo build
struo query targets
```

If Struo builds something and then lists targets, it can read your project as it
is. Continue with `struo test`, and use the page below when you need more. If it
says that it found no project, look for your language in the second table.

## Projects Struo reads without new files

| Your project has | Explore |
| --- | --- |
| `Cargo.toml` | [Rust](/guide/graph/rust) |
| `go.mod` or `go.work` | [Go](/guide/graph/go) |
| `mix.exs` | [Elixir](/guide/graph/elixir) |
| `.xcodeproj` or `.xcworkspace` | [Xcode Projects](/guide/graph/apple/xcode) |
| `Package.swift` | [Swift Packages](/guide/graph/swift-packages) |
| `CMakeLists.txt` | [CMake](/guide/graph/cmake) |
| `workspace.blood` or `package.blood` | [Blood](/guide/graph/blood) |
| `nx.json` | [Nx](/guide/graph/nx) |
| `turbo.json` | [Turborepo](/guide/graph/turborepo) |
| `pnpm-workspace.yaml` | [JavaScript and TypeScript](/guide/graph/javascript) |
| `Dockerfile` | [Container Images](/guide/graph/containers) |
| `MODULE.bazel` or `WORKSPACE` | [Bazel](/guide/graph/bazel) |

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

Struo supports the common features of each tool, not all of them. When it meets
one it doesn't know, it stops and says so instead of building something
different. Compare the result with your current build before you replace it.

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

## Anything else

If your language isn't listed, you can still reuse its results. Wrap the command
you run today in a [script](/guide/scripted/) with its inputs and outputs. You can
also [write your own target kind](/guide/graph/starlark#write-your-own-target-kind).

## Move a project one step at a time

You don't have to move everything at once:

1. Pick something you run often that always gives the same result for the same
   files.
2. Build it with Struo, then build it again and check that nothing runs.
3. Change one file and check that only the affected work runs.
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

If Struo fails to read your project, or its targets don't match your native
build, export a copy that shows the problem without your source code:

```sh
struo query graph-repro
```

The copy is in `.struo/graph-repro/`. Project files and lockfiles keep their
contents, Swift files keep only their import lines, and every other file is
empty. Struo removes the credentials it recognizes. Look through the files
yourself before you share them, because a project file can still name a private
server.

The command also prints a link that opens an issue with the details filled in.
Nothing is sent until you submit it. Describe what your native build does
differently, and attach `graph-repro.tar.gz` from the same directory.

## Next steps

- [Graph](/guide/graph/): how targets work, and how to declare one.
- [Run Tests](/guide/graph/testing): run tests and read the results.
- [Target kinds](/reference/prelude/): every kind, with its settings and
  examples.
