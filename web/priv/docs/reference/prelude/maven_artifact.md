# `maven_artifact`

A `maven_artifact` downloads one JAR or AAR from a Maven repository and checks it against its
pinned checksum. [`gradle_dependencies`](/reference/prelude/gradle_dependencies) creates one for
each archive it selects, so you meet this kind in queries and don't usually declare it.

Print a starter that creates some:

```sh
struo query example maven_artifact gradle-dependencies-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `group` | string | yes |  | Maven group |
| `module` | string | yes |  | Maven artifact name |
| `version` | string | yes |  | Locked version |
| `file` | string | no |  | Selected JAR or AAR file name, or empty for an explicitly selected module that has only metadata |
| `integrity` | map&lt;string,string&gt; | no | `{}` | The expected checksum, keyed by algorithm. Needed for an archive |
| `urls` | list&lt;string&gt; | no | `[]` | Mirrors to try in order. Needed for an archive |

Struo sets the attributes whose names start with `_`. Don't write them.

## Providers and verbs

The target emits `maven_artifact` and `java_library`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `jar` |

## JARs

For a JAR, the target provides `java_library` with `compile_jar` and `runtime_jar`. A module
that has only metadata, selected through its owner's `artifacts` map, provides no JAR and
downloads nothing.

Downloads use the configured caches. The cache key holds the checksum and the output location,
not the mirror URLs. Struo does not change native lockfiles.

## AARs

`gradle_dependencies` unpacks the AAR and reads its contents before any consumer uses it, so an
AAR must go through that target. Consumers receive `classes.jar` when there is one, then the
JARs in `libs/` in sorted order, the assets, and the native libraries of each ABI. An AAR with
only assets or native libraries has an empty Java classpath. No Android SDK is needed.

An AAR with resources or symbols, manifest declarations that need merging, consumer rules, or
contents Struo does not know fails before a consumer runs. Keep Gradle for those.

## Target names

An artifact imported from a lockfile is named after a digest of its full `group:name:version`
coordinate. The name of a selected artifact also includes the native variant and the file.
Artifacts that come from a repository are named per configuration, so two configurations never
claim the same target.
