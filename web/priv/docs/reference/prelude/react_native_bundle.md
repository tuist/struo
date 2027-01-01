# `react_native_bundle`

A `react_native_bundle` turns the JavaScript of a React Native app into one file for iOS or
Android with [Metro](https://metrobundler.dev/), and compiles it to
[Hermes](https://reactnative.dev/docs/hermes) bytecode. Declare one per platform and list it in
the `deps` of the app target that ships it.

## Example

```starlark
react_native_bundle(
    name = "AndroidBundle",
    srcs = ["index.js", "App.tsx", "app.json", "babel.config.js", "metro.config.js"],
    deps = ["./Dependencies"],
    metro_config = "metro.config.js",
    platform = "android",
)
```

`Dependencies` is a [`react_native_dependencies`](/reference/prelude/react_native_dependencies)
target.

Print the complete starter, with its source files:

```sh
struo query example react_native_bundle react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | `ios` or `android` |
| `entry` | string | no | `index.js` | JavaScript entry file |
| `bundle_name` | string | no | `main.jsbundle` | Final bundle filename |
| `metro_config` | string | no |  | Package-relative Metro configuration |
| `dev` | bool | no | `false` | Generate a development bundle |
| `minify` | bool | no | `true` | Minify Metro output |
| `hermes` | bool | no | `true` | Compile to Hermes bytecode |
| `bundle_args` | list&lt;string&gt; | no | `[]` | Additional Metro arguments |
| `max_workers` | int | no | `4` | Metro transform workers; the bundle reserves CPU and memory for each |
| `node` | string | no | `node` | Node.js executable |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `react_native_dependency_set` | Exactly one target with the locked packages |

## Providers and verbs

The target emits `react_native_bundle`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `bundle`, `source_map`, `assets` |

Apple and Android app targets that depend on this one use its JavaScript sources for builds
other than debug.

## Metro workers

Metro would otherwise start one worker per CPU core, and each can use several hundred megabytes
in a large app. Struo passes `max_workers` to Metro and reserves 1 GiB plus 768 MiB per worker
from its memory budget. It rejects `--max-workers` in `bundle_args`, because that would bypass
the reservation.

## Hermes

Struo takes the Hermes compiler from the locked React Native packages, on macOS, x86-64 Linux,
and x86-64 Windows. Analysis fails on other hosts. React Native 0.83 and later use the locked
`hermes-compiler` package. Earlier releases ship the compiler inside `react-native`, so their
lockfiles need no such entry. Hoisted and isolated dependency layouts both work. The source map
combines those of Metro and Hermes.
