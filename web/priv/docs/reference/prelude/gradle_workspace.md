# `gradle_workspace`

A `gradle_workspace` compiles the main Java sources of a Gradle project without running Gradle. Struo
finds a `build.gradle` or `build.gradle.kts` with a single Java project on its own, so declare this
target only to change one of the settings below. It understands a limited set of
[declarations](#supported-declarations) and doesn't replace Gradle for other projects.

## Example

```starlark
gradle_workspace(
    name = "gradle",
    resolver_inputs = [
        "*.gradle",
        "*.gradle.kts",
        "gradle.properties",
        "gradle.lockfile",
        "gradle/*.toml",
        "gradle/verification-metadata.xml",
        "src/**/*.java",
    ],
    metadata_refresh = "reviewed-update-2",
)
```

Print the complete starter, with its source files:

```sh
struo query example gradle_workspace gradle-workspace-minimal
```

Install Java 17, then run `struo build compileJava` in the project directory.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | The scripts, Gradle files, and Java sources to read |
| `java_home` | string | no | `JAVA_HOME`, or the JDK of `javac` on your `PATH` | JDK to compile with |
| `gradle_home` | string | no |  | Accepted without effect |
| `metadata_refresh` | string | no | from the lockfile and verification file | Change this value to ask the repositories again instead of reusing saved answers |
| `metadata_cache_only` | bool | no | `false` | Use saved answers only, and never contact a repository |
| `lock_mode` | string | no | from the script | `locked` or `update`, to override what the script says about `gradle.lockfile` |

Locking is on when the script calls `dependencyLocking { lockAllConfigurations() }`. Without it, Struo
ignores an existing `gradle.lockfile`. With `lockMode = LockMode.STRICT`, the lockfile has to cover
`compileClasspath`. In the default mode, Struo selects versions without pins when it doesn't.
`update` also selects without the old pins, and writes no files.

A project with dependencies needs `gradle/verification-metadata.xml`. Compiling waits only for the compile classpath.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `gradle_compilation`, `java_library` | Set by Struo to the compilations it found |

## Providers and verbs

The target emits `gradle_workspace`. Its verb is `build`, without named output groups.

## What gets built

`compileJava` compiles `src/main/java` into an archive that holds only classes. It does not process Java resources, apply JAR settings, run tests or prepare a runtime classpath, so keep using Gradle for those tasks. It also does not run annotation processors. Generate those sources into `src/main/java` first, or keep compiling the project with Gradle.

A project with a `module-info.java`, or with sources that resolve outside the project directory, fails to load. Source files do not need to be UTF-8, but Gradle scripts and configuration files do. A dependency that selects an Android archive fails, because `javac` cannot read the classes inside it. Use a JAR variant, or an [`android_library`](/reference/prelude/android_library) target.

## Projects Struo leaves alone

A [`react_native_android_application`](/reference/prelude/react_native_android_application) target
owns the Gradle scripts that its `srcs` match, without those in `exclude_srcs`. Struo creates no
targets for the scripts it owns.

Kotlin and Android plugins aren't supported, also when a script uses them together with Java. Struo
then creates no targets, and not some of them. It never runs the Gradle wrapper or the init scripts in
your home directory.

## Supported declarations

### Plugins and repositories

Struo reads the `java` and `java-library` plugins, in Groovy also through `apply plugin:`. Repositories can
be `mavenCentral()`, `google()`, and Maven repositories with a URL. A URL is either HTTPS without
credentials, or a path inside the project. It can use local values, interpolation, and conditions, and a
later assignment replaces an earlier one. Comments and arguments over several lines work, and multiline
strings don't.

### Java compiler options

Without other settings, Struo compiles for Java 17. A script can set a Java 17 toolchain, source and target
compatibility from Java 6 to 17, `options.release`, the encoding, debug information, warnings, and
deprecation and verbose output. Configure the task with `tasks.named('compileJava') { ... }` in Groovy or
`tasks.compileJava { ... }` in Kotlin, where the release is `options.release.set(11)`.

Expressions can use local values, arithmetic, conditionals and Java version constants. `JavaVersion.VERSION_11` is not the integer `11`: you can compare it for equality and assign it to source or target compatibility, but using it in a string, in arithmetic or in an ordering comparison fails.

### Dependencies

Declare Maven coordinates in the standard Java dependency configurations. Declarations can use local values, string interpolation and conditionals. Library accessors such as `libs.example.core` read the default version catalog, including referenced versions. Catalog bundles and custom catalogs are not supported, so list each library separately.

Versions of dependencies and constraints can use `require`, `strictly`, `prefer`, and `reject`, and the order
matters as in Gradle: setting a version clears earlier rejections, `require` clears `strictly`, and each
`reject` replaces the one before. A constraint doesn't add a module. Exclusions take `group` and `module`, and
one that is missing matches everything.

### Configurations

Scripts can use `create`, `getByName`, `extendsFrom`, locking for one configuration, `defaultDependencies`,
and `withDependencies`. Default dependencies apply only while the configuration has none of its own;
inherited ones don't count. `afterEvaluate` runs before `gradle.projectsEvaluated`, and both before the
dependencies are read. Code for a configuration that nothing asks for never runs.

`copyRecursive()` copies inherited dependencies as they are at that moment. It fails for a configuration
that uses `defaultDependencies` or `withDependencies`. Changing `extendsFrom`, or adding such code, after the
dependencies were read fails too.

### Settings

Struo reads `rootProject.name` and the repositories in `pluginManagement` and
`dependencyResolutionManagement`, which can be `google()`, `mavenCentral()`, `gradlePluginPortal()`, and Maven
URLs. `repositoriesMode` decides which list dependencies use:

| Mode | Repositories |
| --- | --- |
| `PREFER_PROJECT`, the default | Those of the project, or those of the settings when the project has none |
| `PREFER_SETTINGS` | Only those of the settings, even when there are none |
| `FAIL_ON_PROJECT_REPOS` | Those of the settings. A repository in the project fails |

Set it with `dependencyResolutionManagement { repositoriesMode.set(RepositoriesMode.PREFER_SETTINGS) }` or by
assignment. The last one wins. It doesn't apply to plugins.

## Fix a `gradle_dsl_unsupported` error

Struo reports `gradle_dsl_unsupported`, with the file and the declaration, when a script does something it
can't read. It then creates no targets and doesn't run Gradle instead. Common causes are:

- Kotlin or Android plugins, plugins with a version, settings plugins, `buildSrc` and applied scripts;
- a settings file that includes other projects or selects another root build file;
- custom tasks or task actions, compiler argument providers, custom source directories and other compilers.

Remove the declaration, keep building that project with Gradle, or declare explicit targets such as [`gradle_java_compile`](/reference/prelude/gradle_java_compile) with [`gradle_dependencies`](/reference/prelude/gradle_dependencies). In `gradle_dependencies`, `metadata_mode = "native"` reads scripts the same way and fails on the same declarations; the `declared` and `repository` modes do not read scripts.

A Kotlin DSL script that loads can still contain errors that Gradle would report, because Struo does not check names and types in branches that do not run. Run Gradle to validate the script itself.

To update the lockfile from Struo, use [`gradle_dependencies`](/reference/prelude/gradle_dependencies#explicit-lock-updates) with explicit requirements. This target cannot propose lockfile changes.

## Can Struo use a Gradle remote build cache?

Struo doesn't read or write Gradle task results. For supported Java projects,
`struo build compileJava` runs `javac` directly and caches the result in Struo.
To reuse those classes across machines, [share a Struo cache](/guide/infrastructure#share-results-across-machines).
For tasks you still run with Gradle, configure [Gradle's build cache](https://docs.gradle.org/current/userguide/build_cache.html) separately.
