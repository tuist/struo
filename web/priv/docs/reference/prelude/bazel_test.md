# `bazel_test`

Resolver-generated [Bazel](https://bazel.build) test rule materialized as a
Struo graph target.

## Description

`bazel_workspace` generates `bazel_test` for rules whose class ends in `_test`.
Direct authoring in `struo.star` is rejected; the resolver ties `bazel_label`
and `bazel_rule_kind` to the selected native graph.

Build can execute a supported default, hidden, and validation action closure
without running tests. The pinned analysis bridge requires the installation,
compiled bridge, driver, real Python interpreter, and OS confinement described
in the [Bazel guide](/guide/graph/bazel). Struo supplies demanded repository
producers; it does not invoke native dependency selection.

Graph-owned test and coverage execution remain unsupported. Setting
`coverage_per_test = true` does not enable `bazel coverage` delegation or bypass
this restriction. Test-root queries and declared test verbs do not imply
an executable graph-owned test strategy. Required unsupported actions fail
explicitly instead of falling back to native Bazel.

Spawn caching requires complete `toolchain_inputs` on the workspace seed.
Native analysis remains uncached, affected selection remains conservative, and
the integration does not certify precise coverage-based test exclusion.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bazel_label` | string | yes |  | Resolver-owned native test label, for example `//src:kura_lib_test`. |
| `bazel_rule_kind` | string | yes |  | Resolver-owned native rule class, for example `cc_test`. |
| `bazel` | string | no | `bazel` | Legacy executable setting forwarded from the seed; not a native-solving fallback. |
| `env` | map&lt;string,string&gt; | no | `{}` | Declared analysis and execution environment. Native action environments take precedence. |
| `toolchain_inputs` | list&lt;string&gt; | no | `[]` | Complete implicit host toolchain inputs. Required for spawn caching. |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Retained runtime configuration; does not enable graph-owned tests. |
| `coverage_per_test` | bool | no | `false` | Legacy coverage setting; graph-owned coverage remains unsupported. |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Retained coverage source configuration; does not enable graph-owned coverage. |

## Providers and verbs

The target emits `bazel_test` and `bazel_target` and declares `build` and
`test`. The graph-owned implementation supports build and metadata only.

## Direct use

Build a supported test rule's artifacts without executing its tests:

```sh
struo build bz_src_kura_lib_test
```

`struo test` and matched compatibility-wrapper test requests fail for graph-owned
Bazel targets. Other wrapper argument shapes can pass through to native Bazel;
that route uses native solving and caches outside Struo's graph.

See [`bazel_workspace`](/reference/prelude/bazel_workspace) for seed attributes
and the [Bazel guide](/guide/graph/bazel) for exact wrapper routing.

## Sources

- [Bazel command-line reference](https://bazel.build/reference/command-line-reference)
  describes native test semantics, not a supported graph-owned test path.
