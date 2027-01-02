# `android_library`

An `android_library` compiles Java and Kotlin code for Android, with optional resources, into
a JAR and an AAR that apps and other libraries use. Declare one for each reusable part of an
app.

## Example

```starlark
android_library(
    name = "Greeting",
    srcs = ["src/**/*.kt"],
    namespace = "dev.struo.greeting",
    manifest = "AndroidManifest.xml",
)
```

Print the complete starter, with its source files:

```sh
struo query example android_library android-library-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `AndroidManifest.xml` | Package-relative Android manifest. When it is missing or has no `package` attribute, the package comes from `namespace`, as in the Android Gradle plugin |
| `resource_files` | list&lt;string&gt; | no | files under `res` | Android resource file glob patterns |
| `resource_dirs` | list&lt;string&gt; | no | `["res"]` | Resource roots passed to `aapt2 compile` |
| `assets` | list&lt;string&gt; | no | `[]` | Android asset file glob patterns |
| `asset_dirs` | list&lt;string&gt; | no | `["assets"]` | Asset roots packaged into the AAR |
| `assets_dir` | string | no |  | One asset root, as another way to write `asset_dirs` |
| `namespace` | string | no |  | Java package for generated R classes |
| `custom_package` | string | no |  | Java package for generated R classes, as in Bazel. Used instead of `namespace` when both are set |
| `package` | string | no |  | Java package for generated R classes when `namespace` and `custom_package` are unset |
| `compile_sdk` | int | no | highest installed | Android SDK API level used for android.jar |
| `min_sdk_version` | int | no | `23` | Minimum Android API level |
| `target_sdk_version` | int | no | `compile_sdk` | Target Android API level |
| `build_tools_version` | string | no | highest installed | Android SDK build-tools version |
| `android_sdk` | string | no | env | Android SDK root, otherwise `ANDROID_HOME` or `ANDROID_SDK_ROOT` |
| `java_language_level` | string | no | `17` | Java source and target level passed to `javac` |
| `javac_opts` | list&lt;string&gt; | no | `[]` | Additional `javac` flags |
| `javacopts` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for additional `javac` flags |
| `kotlinc_opts` | list&lt;string&gt; | no | `[]` | Additional `kotlinc` flags |
| `source_sets` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Kotlin Multiplatform source set name, such as `commonMain`, to Kotlin source patterns, each compiled as its own fragment. Kotlin sources in `srcs` form the Android fragment, which refines every source set |
| `source_set_depends_on` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Source set name to the source sets it depends on |
| `neverlink` | bool | no | `false` | Use this library only for compiling, and leave it and what it needs at run time out of applications |

To use another copy of a tool than the one Struo finds, set its path in `javac`, `jar`,
`java`, `java_home`, `kotlinc`, `kotlin_home`, `kotlin_stdlib`, or `aapt2`. All are
strings and optional.

Declared but unsupported attributes: `enable_data_binding`, `idl_srcs`,
`idl_import_root`, `idl_parcelables`, `idl_preprocessed`, `plugins`, and
`proguard_specs`. Setting one stops the build, even to its default. For Android Interface
Definition Language files and annotation processors, generate the sources first
and list the results in `srcs`. Keep building the library with Gradle if it
needs data binding.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `android_library`, `android_resource`, `android_native_library`, `java_library` | Android and Java libraries, resources, and native libraries consumed by this library |

## Providers

The target emits `android_library`, `android_archive`, and
`java_library`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `jar`, `aar`, `resources` |

## Outputs

| Output | Location |
| --- | --- |
| Classes jar | `.struo/out/<target>/<name>.jar` |
| AAR | `.struo/out/<target>/<name>.aar` |
| Static resource package | `.struo/out/<target>/resources.apk` |
| R text symbols | `.struo/out/<target>/R.txt` |

The AAR does not contain native libraries or ProGuard consumer rules. Struo
targets still receive native libraries through `deps`. If you publish the AAR
for other builds, distribute its native libraries and consumer rules separately.

Packaging needs `jar` from JDK 17 or newer. Entries get fixed timestamps, so the same
content always gives the same JAR and AAR.

## Resources

Put resources and assets that several targets share in an
[`android_resource`](/reference/prelude/android_resource) target and list it in `deps`.
Targets that depend on this library receive its JARs, its resource package, and the native
libraries of everything in its `deps`.

## The same target in other tools

- [`android_library` in Bazel's rules_android](https://bazelbuild.github.io/rules_android/#android_library)
- [`android_library` in Buck2](https://buck2.build/docs/prelude/rules/android/android_library/)
- [`com.android.library` in the Android Gradle plugin](https://developer.android.com/build)
