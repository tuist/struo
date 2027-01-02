# `pub_workspace`

Reads `pubspec.yaml` and the package directories in its `workspace` list.
Struo creates `pub` automatically for a [Dart project](/guide/graph/dart).
`struo lock` resolves the whole workspace together and records pub.dev
packages under `struo.lock/pub/`. Declare `pub_workspace` to set extra input globs
relative to that root, inherit non-secret environment variables for tests,
or allow named packages to reuse test results.

```starlark
pub_workspace(
    name = "pub",
    test_data = ["fixtures/**/*"],
    test_env_inherit = ["GREETING_LANGUAGE"],
    cache_tests = ["greeting"],
)
```

Set `sdk_version` to an exact version such as `"3.9.2"` to override the
automatic SDK pin, including during updates. Run `struo lock` after changing it.
`build` selects the package checks and binaries when `dart` is on `PATH`.
`struo test` runs suites afresh unless listed in `cache_tests`. It selects the
discovered suites. A package with `resolution: workspace` belongs to the
parent workspace. Run Struo at that root. A Flutter SDK dependency excludes
the workspace from plain Dart execution.

## Read next

- [Dart](/guide/graph/dart): build, test and lock a package.
- [`dart_test`](/reference/prelude/dart_test): how a test suite runs.
