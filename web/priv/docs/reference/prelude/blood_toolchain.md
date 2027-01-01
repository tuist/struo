# `blood_toolchain`

A `blood_toolchain` downloads the Blood compiler that `toolchain` names in `workspace.blood` or
`package.blood`, for the computer that runs the build.
[`blood_workspace`](/reference/prelude/blood_workspace) creates it. You don't declare it
yourself.

To see a project that leads to one, print its starter:

```sh
struo query example blood_toolchain blood-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `version` | string | no | `toolchain` in the manifest | Release to download |
| `checksums` | map&lt;string, string&gt; | no | `{}` | SHA-256 of the archive for each platform, for a release Struo does not know |

## Providers

The target emits `blood_toolchain`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

## Supported releases

Struo has the checksums of Blood 0.0.22 for `linux-arm64`, `linux-x86_64` and
`macos-arm64`. Releases are not compatible with each other, and Struo stops when a project
names another one. To try one anyway, set `checksums` on the workspace. The build
also stops if that release writes its intermediate code in a format Struo doesn't know.
