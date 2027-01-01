# Providers

The dictionary an implementation returns is the target's contract with everything
that depends on it. Return JSON data and transitive sets, with small, documented
fields such as output paths, flags and inputs. Declare in `providers` the names
that dependents ask for in `dep(...)`.

These fields have a meaning to Struo or to several kinds:

| Field | Meaning |
| --- | --- |
| `label_id` | `ctx["label"]["id"]`, so a consumer can name the target |
| `default_output` | The main output |
| `files`, `source_tree_paths` | Files for other targets' `srcs`; see [Generated sources](/reference/modules/schema#generated-sources) |
| `struo_executable`, `executable` | A program; see [Executables](#executables) |
| `container_image`, `layout` | A container image; see [Container images](#container-images) |
| `artifact_info` | Files to export or publish; see [Artifact providers](#artifact-providers) |
| `test_info` | A test run; see [Test kinds](/reference/modules/tests) |
| `lint_info` | An analyzer run; see [Lint kinds](/reference/modules/linting) |
| `affected_inputs`, `affected_input_patterns` | Extra workspace-relative files or directories, and globs, that select this target's tests when they change. Globs also match deleted files |
| `affected_test_entry` | One literal workspace-relative test entry file. A change selects this test and any other consumers. When the file exists and input information is complete, the entry counts as an owner for the whole-suite fallback. Extra inputs alone do not |
| `action_completion_outputs` | Outputs to release early; see [Start before dependencies finish](/reference/modules/schema#start-before-dependencies-finish) |
| `materialize_before_dependent_analysis` | `True` restores this target's outputs from the cache before its dependents are analyzed. Use it when they read the files during analysis. Cannot be combined with early outputs |
| `user_command` | `True` says that the target runs a command its author wrote. When the result came from the shared cache and a target that depends on it fails, Struo names it in a hint, because files it wrote outside its outputs are missing |

If a library needs different files to link and to run, return two fields. For files
to package at run time, keep the owning target, the path in the bundle, the module
name and all output files together, so the final step can copy and sign them.

Put tool versions and compiler paths that should invalidate results in
`toolchain_identity`. Never put secrets in arguments, provider fields or names.

## Executables

Return `struo_executable` for a program that other targets run or package. The
helper builds both fields:

```starlark
def _tool_impl(ctx):
    binary = declare_output("tool")
    run_action(argv = ["compiler", "-o", binary], outputs = [binary])
    provider = {"label_id": ctx["label"]["id"], "default_output": binary}
    provider.update(_struo_executable_fields(
        binary,
        runtime_files = [],
        os = "linux",
        architecture = "arm64",
        linkage = "static",
    ))
    return provider
```

`struo_executable` is `True`. `executable` holds `path`, `runtime_files`, `os`,
`architecture`, `variant` and `linkage`, which defaults to `"unknown"`. A consumer
asks for the provider and does not need to know the language:

```starlark
deps = [dep("programs", ["struo_executable"], "Programs to package.")]
```

## Container images

The image kinds, such as [`oci_image`](/reference/prelude/oci_image) and
[`dockerfile_image`](/reference/prelude/dockerfile_image), return
`container_image = True` with these fields:

| Field | Value |
| --- | --- |
| `layout` | Directory in the Open Container Initiative image layout. A `dockerfile_image` has it only when its builder can export one |
| `archive` | Archive that a container engine can load |
| `platform` | The image's platform |
| `tag`, `tags` | The first name, and all names |
| `onbuild` | Whether the image declares `ONBUILD` triggers, or `None` when unknown |

`dockerfile_image` adds `execution_mode`, and `fallback_reason` when automatic mode
used whole-file execution. To write an image from your own kind, use
`write_archive` for layers and pass them to `oci_layer`.

## Values from built-in kinds

| Provider | Fields |
| --- | --- |
| `java_library` | `transitive_compile_jars`, `transitive_runtime_jars`; `transitive_asset_roots`, `transitive_asset_files` and `transitive_android_native_libraries` for content from Android archives |
| `apple_application` | `app_executable` and `app_files`. Use them instead of building paths, because the bundle layout differs by platform |
| `apple_framework` | `swift_testing` and `xctest_support`: whether importing it needs the platform's test frameworks |
| C libraries | Headers, include directories, defines, libraries, archives and data as transitive sets, such as `transitive_headers`; `transitive_linkopt_groups` beside the flat `transitive_linkopts` |
| `rust_crate` | `rlib` and `transitive_rlibs`; `rmeta` and `transitive_metadata`, when the compiler released metadata; `transitive_sources`. The `transitive_` fields are transitive sets |
| `javascript_dependency_set` | See [JavaScript workspace builds](/reference/modules/helpers#javascript-workspace-builds) |
| `apple_generated_files` | See [Apple Generated Files](#apple-generated-files) |
| `swift_package_plugin` | See [Swift Package Plugin](#swift-package-plugin) |

Read a field that may be a list or a set with `_transitive_list(value)`.

## Apple generated files

[`swift_package_build_tools`](/reference/prelude/swift_package_build_tools) returns
`apple_generated_files` to `apple_library`, `apple_application`,
`apple_test_bundle` and `swift_macro`:

| Field | Value |
| --- | --- |
| `label_id` | The target |
| `generated_files_root` | Workspace-relative directory of the generated files |
| `generated_target_name` | The package target the files belong to |
| `generated_build_role` | `tools` for this computer, or `destination` |
| `generated_clang_flags` | JSON flag lists keyed by `c` or `cxx` |
| `build_tool_replies` | One JSON file per plugin with the messages it sent, when Struo plans the plugins |
| `build_tool_manifest` | The planning manifest, when the Swift toolchain plans them |

Exactly one of the last two is present. Read it after the dependency finishes,
through a [planner](/reference/modules/deferred#declare-actions-during-a-build). It lists the outputs that commands
declared and the files that commands which run before the build left behind.
Compile the sources, add the headers to the search paths and inputs, and package
the resources.

## Swift package plugin

[`swift_package_plugin`](/reference/prelude/swift_package_plugin) compiles one
build-tool plugin and returns these fields to `swift_package_build_tools`. Paths
are workspace-relative:

| Field | Value |
| --- | --- |
| `label_id` | The target |
| `plugin_name` | Name of the plugin |
| `plugin_executable` | The compiled plugin |
| `plugin_host` | The program that exchanges messages with it |
| `plugin_tools` | Each tool's `path` and supported `triples`, by the name the plugin asks for |
| `plugin_search_directories` | Directories to search for tools |

## Artifact providers

To support `struo artifact` export and publication, declare
`verb("artifact", ["default", "artifact"])` and the `struo_artifact_info` provider,
and return:

```starlark
{
    "artifact_info": {
        "schema": "struo.artifact_info.v2",
        "automatic_publication": False,
        "artifacts": [{
            "name": "product",
            "payloads": {"content": {"path": output, "media_type": "application/zip"}},
            "interfaces": {},
            "selectors": {"os": "linux", "arch": "aarch64"},
        }],
    },
}
```

| Field | Rules |
| --- | --- |
| `artifacts` | 1 to 128 records |
| `name`, and payload names | 1 to 128 ASCII letters, digits, `.`, `_` or `-` |
| `payloads` | 1 to 128 per artifact. Each `path` is a declared output file in the workspace, also after following links. Package a directory with `write_archive` |
| `interfaces` | At most 32. Versioned names mapped to `{"payload": "content", "spec": {...}}`. The payload must exist. Unknown interfaces are kept and nothing runs them |
| `selectors` | At most 32 facts that tell variants apart, such as the platform |
| `automatic_publication` | `True` lets a build publish everything in the record |

The provider's metadata, and each exported metadata document, hold at most one
mebibyte.

Add `"optional": True` to a payload that may not exist, such as an icon, and write
an empty file when there is none. Struo then leaves it out, along with each
top-level `spec` entry whose key ends in `_payload` and names it. An interface's own
`payload` cannot be optional.

`automatic_publication = True` is not enough to publish from a build. The
workspace must set `publish_on_build`, and someone must allow the destination with
`struo artifact publish <target> --allow-on-build`. The setting needs
`struo.artifact_info.v2`; `v1` rejects it. Explicit export and publication work
without it. See [Artifacts](/guide/infrastructure/artifacts).

Declare packaging actions only when `ctx["verb"] == "artifact"`, so an ordinary
build does not package anything.

## Transitive sets

A field that grows with every dependency, such as headers or libraries, gets slow
when each target copies its dependencies' lists. A transitive set holds the target's
own items and refers to its dependencies' sets:

```starlark
headers = transitive_set(
    direct = own_headers,
    transitive = [dep.get("transitive_headers") for dep in ctx["deps"]],
)
```

`transitive_set(*, direct = [], transitive = [])` holds strings. Entries of `transitive`
can be sets, lists of strings, or `None`, which is skipped. The items are the direct
ones, then each entry in order, with only the first occurrence of each item.

| Operation | Result |
| --- | --- |
| `set.to_list()` | The items as a list. Call it only where you need them, because it reads the whole set |
| `set.to_list(order = "topological")` | Each target's items before those of its dependencies, also when several targets share one. The default order is `"preorder"`, and other names fail |
| `bool(set)` | True when it has an item |
| `a == b` | True for the same items in the same structure |
| `len`, `in`, `+`, iteration | Fail, with a message that points to `to_list()` |

Pass a set to `run_action(inputs = ...)` and `cmd_args(...)` as it is, or inside a
list with strings. The command sees the same order as `to_list()`. The structure is
part of the cache key, so changing a list to a set can run an action once more.
Return a set in a provider field to pass it on.

Keep an option and its argument, such as `-framework Foo`, together by storing link
options in groups:

| Helper | Returns |
| --- | --- |
| `_linkopt_groups(label_id, own, transitive)` | A set with this library's options as one group |
| `_dep_linkopt_groups(dep, flat)` | A dependency's groups, or its `flat` list as one group |
| `_linkopts_of_groups(groups)` | The options as a list, each library once and before the libraries it depends on |
