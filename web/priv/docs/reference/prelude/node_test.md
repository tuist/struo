# `node_test`

A `node_test` runs one test file with Node.js's built-in test runner. Declare one target per
file, then choose files by target name. It needs Node.js 24 or later.

## Example

```starlark
node_test(
    name = "greeting",
    srcs = ["src/**/*.mjs"],
    entry = "test/greeting.test.mjs",
)
```

```sh
struo test greeting
```

Print the complete starter, with its source files:

```sh
struo query example node_test node-test-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `entry` | package_relative_path | yes |  | Package-relative path of the test file. It is one file, not a pattern |
| `node` | string | no | `node` | Node.js 24 or later executable name, absolute path, or workspace-relative path |
| `tsx` | bool | no | `false` | Load the TypeScript loader [`tsx`](https://tsx.is) before the test file. Install `tsx` in the package |
| `data` | list&lt;string&gt; | no | `[]` | Patterns of other files the test reads |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables for the test |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through test discovery |
| `timeout_ms` | int | no |  | Timeout in milliseconds |

List imported sources in `srcs`, and fixtures and configuration in `data`. Struo adds the
`package.json` files, lockfiles, and installed dependencies between the test file and the
workspace root. It does not install dependencies or read scripts from `package.json`.

## Dependency Edges

`deps` names targets whose changes should select this test target.

## Providers and verbs

The target emits `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |

## How a test runs

The file runs in its own process with the package as the working directory. Runs are not cached.

`struo test --all --jobs 2` runs several targets at once. Each result has the counts and keeps
Node's TAP report with the names of the individual cases. Struo cannot list, filter, or measure
the coverage of single cases. Keep tests in one file when they share global setup or need to run
in the same process.

With `tsx = True`, Struo starts Node with `--import tsx`. Declare the files the loader reads,
such as `tsconfig.json`.
