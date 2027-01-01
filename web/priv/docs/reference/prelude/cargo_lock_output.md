# `cargo_lock_output`

A `cargo_lock_output` holds the `Cargo.lock` that a
[`cargo_lockfile`](/reference/prelude/cargo_lockfile) target proposes. Struo creates it. You
don't declare it yourself.

To see a project that leads to one, print its starter:

```sh
struo query example cargo_lock_output cargo-native-lockfile
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `content` | string | yes |  | Text of the proposed `Cargo.lock` |
| `proposal` | string | yes |  | The change to your sources, as JSON for `struo edit sources` |

## Providers and verbs

The target emits `cargo_lock_output`. Its verb is `build`, without named output groups.
