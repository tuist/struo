# `react_native_autolinking`

A `react_native_autolinking` finds the native modules in a project's dependencies with the React
Native community's
[autolinking](https://github.com/react-native-community/cli/blob/main/docs/autolinking.md) and
writes them to a JSON file without absolute paths. Declare one and list it in the `deps` of the
app targets.

## Example

```starlark
react_native_autolinking(
    name = "Autolinking",
    srcs = ["package.json", "package-lock.json", "app.json"],
    deps = ["./Dependencies"],
)
```

`Dependencies` is a [`react_native_dependencies`](/reference/prelude/react_native_dependencies)
target.

Print the complete starter, with its source files:

```sh
struo query example react_native_autolinking react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `node` | string | no | `node` | Node.js command |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `react_native_dependency_set` | Exactly one target with the locked packages |

## Providers and verbs

The target emits `react_native_autolinking`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `modules_snapshot` |
