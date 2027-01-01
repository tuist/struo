# `react_native_codegen`

A `react_native_codegen` generates the native interfaces of a React Native app and its native
modules with the official
[Codegen](https://reactnative.dev/docs/the-new-architecture/what-is-codegen). Declare one per
platform and list it in the `deps` of the app target.

## Example

```starlark
react_native_codegen(
    name = "CodegenApple",
    srcs = ["package.json", "package-lock.json", "app.json"],
    deps = ["./Dependencies"],
    platform = "ios",
)
```

`Dependencies` is a [`react_native_dependencies`](/reference/prelude/react_native_dependencies)
target.

Print the complete starter, with its source files:

```sh
struo query example react_native_codegen react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | `ios`, `android`, or `all` |
| `node` | string | no | `node` | Node.js executable |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `react_native_dependency_set` | Exactly one target with the locked packages |

## Providers and verbs

The target emits `react_native_codegen`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `generated_sources` |
