# `react_native_module`

A `react_native_module` records one native module of a React Native app, so that you can find it
in the graph. [`react_native_dependencies`](/reference/prelude/react_native_dependencies)
creates one for each module in the checked-in `modules_snapshot` file. You don't declare it
yourself.

Print a starter that creates some:

```sh
struo query example react_native_module react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `module_name` | string | yes |  | JavaScript package name |
| `version` | string | yes |  | Locked package version |
| `source_root` | string | yes |  | Installed package source root |
| `ios_podspec` | string | no |  | Path of the podspec |
| `android_source_dir` | string | no |  | Directory of the Android project |
| `android_library_name` | string | no |  | New Architecture Android library name |
| `android_cmake_lists` | string | no |  | Path of the CMake project |
| `android_component_descriptors` | list&lt;string&gt; | no | `[]` | Fabric component descriptor names |
| `pure_cxx` | bool | no | `false` | Whether the module is written entirely in C++ |

Struo sets the attributes whose names start with `_`. Don't write them.

## Providers and verbs

The target emits `react_native_module`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

The target holds only information. The `react_native_dependencies` target provides the package's
files.
