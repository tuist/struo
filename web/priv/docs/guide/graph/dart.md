# Dart

Struo discovers Dart packages and pub workspaces from `pubspec.yaml`.
It can resolve dependencies, analyze packages,
build native command-line programs and run tests. It doesn't build Flutter apps.
Dart support needs a Struo release after 4.13.1.

## Build a package

Install the [Dart SDK](https://dart.dev/get-dart) and put `dart` on `PATH`.
Without the SDK, `struo build` skips automatically selected Dart targets.
If discovery finds an invalid manifest, a missing or nested workspace member,
an unsupported lockfile or a symlink in the sources, Struo warns and skips
the Dart project. Declare `pub_workspace` explicitly to treat these as errors.
Run these commands at the package or workspace root:

```sh
struo lock
struo query targets
struo build
struo test
```

`struo lock` chooses one version per package from pub.dev metadata. The first
lock records the version of `dart` on `PATH` in `struo.lock/pub/dart-sdk.toml`,
or the latest stable version if Dart is absent. Later locks check all workspace
members against that pin, even on machines with a different SDK. Run `struo
lock` once to add the SDK to older locks.

Builds and tests require that exact SDK on `PATH`. Struo doesn't install it.
Run `struo lock --update dart-sdk` to select again, or `struo lock --update
dart-sdk@3.9.2` to pick a version. A full `struo lock --update` also selects
the SDK again. To keep a particular version across updates, declare
`pub_workspace(name = "pub", sdk_version = "3.9.2")` in `struo.star` and
run `struo lock`. The declaration takes precedence over the automatic pin.

Struo starts from `pubspec.lock` when there are no Struo pins. Commit
`struo.lock/pub/`, which records the version and SHA-256 of each pub.dev
package. Struo leaves your `pubspec.lock` and `.dart_tool` alone.

Once Struo has pins, they take precedence over `pubspec.lock`. Builds fetch
and verify the pinned archives, then ask Pub to check the resolution offline.
Run `struo lock` after changing dependencies. It prefers compatible pins and
removes unused ones. Use `struo lock --check` in CI to detect changes without
writing them. Both commands can contact pub.dev and neither runs Pub.

`struo lock --update path` lets Struo choose a new version of `path` while
preferring other pinned versions. Like `dart pub upgrade path`, this can
leave `path` unchanged. To require a specific version and move conflicting
pins if necessary, run `struo lock --update path@1.9.1`. Omit the package
name to upgrade everything the manifests allow.

For a package named `greeting` with `bin/greeting.dart`, try:

```sh
struo build greeting.check
struo run greeting.greeting -- Ada
struo test greeting.test
```

`greeting.check` runs the analyzer. Struo names programs after the package
and the file under `bin/`. `greeting.greeting` compiles the program for this
computer and runs it with `Ada` as the first argument. A second entry point
such as `bin/send.dart` gets the name `greeting.send`.

## What a change rebuilds

Struo always caches analysis results and whole executables. It doesn't track
reads outside the declared inputs. If the analyzer or compiler reads an
undeclared file, changing that file can leave you with a stale result.
Editing a test doesn't recompile the program.
Editing a workspace library invalidates programs and tests that depend on it.
When a package uses a hosted dependency, Struo includes all workspace libraries
because the hosted dependency might use one of them. This can rebuild unrelated
packages. All members also share the manifests and lockfile.

If `analysis_options.yaml` includes local files, list those files in `test_data`
in the root `pub_workspace`. Struo stages these extra inputs for analysis and
tests. It doesn't follow analyzer includes automatically.

## Test caching

Each package with a `test/` file ending in `_test.dart` gets one suite.
**Tests run every time by default.** Struo stages `lib/`, `bin/`, `test/`,
`test_data/`, `test_fixes/`, Dart files and the manifest in `example/`, and the analyzer
and test configuration. It doesn't sandbox
file reads or track external changes. With `cache_tests` enabled, a test that
reads an undeclared file can reuse an outdated pass. Leave packages that use live services,
the clock or files outside the workspace out of `cache_tests`.

If every input is known, list the package name in `cache_tests` in the root
`struo.star`. For example, these tests also read fixture files and a language
setting:

```starlark
pub_workspace(
    name = "pub",
    cache_tests = ["greeting"],
    test_data = ["fixtures/**/*"],
    test_env_inherit = ["GREETING_LANGUAGE"],
)
```

The extra files and environment variables apply to every suite in this
workspace. Their values affect cache reuse. Use only non-secret settings.
Remove a package from `cache_tests` to turn off reuse for that suite.

If tests launch `dart` or another command by name, list `PATH` in
`test_env_inherit`. Struo uses a private `PUB_CACHE`, so even with `PATH`,
launchers that rely on `dart pub global activate` won't see your global
packages. Use a standalone executable or a launcher that sets its own
package cache. Keep test caching off when tools can change at the same path.

For Chrome, you may also need `CHROME_EXECUTABLE`. Tests use a private temporary
directory by default. If Chrome reports that its socket path is too long,
set `TMPDIR` to a short, writable directory and list it in `test_env_inherit`.

## Check that your project fits

- Struo pins public pub.dev archives. It doesn't support Git or private
  registries. Direct relative path dependencies must stay under the pub root.
  Struo stages their manifests and libraries as source inputs. Use
  [pub workspace members](https://dart.dev/tools/pub/workspaces) for nested
  path dependencies.
- List members in the root manifest and set `resolution: workspace` in each
  member. The SDK lower bound must be at least 3.5.0 for workspaces and
  3.11.0 for workspace globs. Struo doesn't support nested workspaces,
  symlinked inputs or fixtures under `.dart_tool/`.
- `struo lock` reports an error if a workspace requires the Flutter SDK.
  Use `flutter pub get` for that workspace. Struo resolves all members
  together, even when you select a single Dart package.
- Run code generators before Struo. The analyzer checks staged sources,
  not every file in the checkout. Run `dart analyze` directly to check
  additional directories such as `tool/` and `example/`.

## Read next

- [Testing](/guide/graph/testing): read failures and run a single test.
- [CI](/guide/ci): share results between CI and your team.
- [`pub_workspace`](/reference/prelude/pub_workspace): every setting of a Dart workspace.
