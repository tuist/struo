# `react_native_metro`

A `react_native_metro` runs the [Metro](https://metrobundler.dev/) development server for a
React Native app, with Fast Refresh. Declare one per app and start it with `struo run`.

## Example

```starlark
react_native_metro(
    name = "Metro",
    srcs = ["index.js", "App.tsx", "app.json", "babel.config.js", "metro.config.js"],
    deps = ["./Dependencies"],
    metro_config = "metro.config.js",
)
```

`Dependencies` is a [`react_native_dependencies`](/reference/prelude/react_native_dependencies)
target.

```sh
struo run Metro
```

Print the complete starter, with its source files:

```sh
struo query example react_native_metro react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `port` | int | no | `8081` | Development server port |
| `host` | string | no | `127.0.0.1` | Development server host |
| `metro_config` | string | no |  | User Metro configuration merged with Struo paths |
| `reset_cache` | bool | no | `false` | Clear Metro's transform cache at startup |
| `node` | string | no | `node` | Node.js executable |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `react_native_dependency_set` | Exactly one target with the locked packages |

## Providers and verbs

The target emits `react_native_metro`.

| Verb | Output groups |
| --- | --- |
| `run` | `default` |

## How the server runs

Metro reads your files directly, so an edit to JavaScript or TypeScript shows up without a
native rebuild. It loads your configuration from the package, which can therefore import files
beside it. Packages come from a private copy of the locked dependencies that lasts as long as
the server, so another build cannot break it.

Metro watches the app's package and that copy. In a monorepo, add the sibling packages in your
Metro configuration. Runs are never cached.
