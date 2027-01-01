# `react_native_workspace`

A `react_native_workspace` finds the build and tests of a React Native library from its
`package.json`. Struo creates it for projects that use
[`react-native-builder-bob`](https://callstack.github.io/react-native-builder-bob/build), so you
need no `struo.star` and don't declare it yourself.

## Example

In the library's directory:

```sh
struo query targets
struo build react-native
struo build library
```

`react-native` builds everything Struo found, and `library` only the library.

Print the complete starter, with its source files:

```sh
struo query example react_native_workspace react-native-library-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | Manifests, lockfiles, and app configuration that Struo reads |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_build` | The builds Struo finds. Struo fills this in |

## Providers and verbs

The target emits no providers.

| Verb | Output groups |
| --- | --- |
| `build` | none |

## What Struo finds

| Target | When |
| --- | --- |
| `library` | `package.json` has a `react-native-builder-bob` section, a `prepack` or `build` script that is `bob build`, and a supported lockfile. `prepack` wins when both match |
| An export per app | A workspace app uses Expo and has a static `app.json` |
| `jest` | The `test` script is `jest`, with Jest configured in `package.json` and its default test patterns |

A `prepare` script that is `bob build` counts as the library build, and does not run while
dependencies are installed. Expo exports JavaScript bundles and assets, not Hermes bytecode or
native apps. Struo downloads missing packages.

Before `struo test jest`, install the development dependencies with the package manager.

For native apps and other layouts, declare the targets yourself. The
[React Native guide](/guide/graph/react-native) shows the whole project.
