# `gradle_workspace`

Load supported single-project Gradle Java declarations from Groovy or Kotlin DSL scripts. Struo evaluates supported declarations, selects and fetches classpaths through graph actions, and invokes `javac` for compilation. Graph loading does not invoke Gradle or Java. This bounded interpreter does not yet replace general dynamic Gradle integration.

## Usage

Native `build.gradle` or `build.gradle.kts` discovery exposes `compileJava` without requiring a Gradle installation. Install Java 17 and `javac` to compile, then run `struo build compileJava` from the project directory. Struo does not invoke native wrappers or user-home init scripts.

An explicit `react_native_android_application` target owns the Gradle scripts matched by its `srcs` after subtracting `exclude_srcs`. Automatic discovery leaves those scripts to the application target, while excluded and unrelated Gradle projects remain discoverable.

Kotlin DSL scripts configuring Java plugins are supported as described in [Supported declarations](#supported-declarations). Kotlin JVM, Multiplatform and Android plugins are rejected, including builds mixing those plugins with Java. No partial Java graph is returned for an unsupported plugin.

An explicit seed can supply toolchain homes or an authorized metadata refresh:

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

`java_home` defaults to `JAVA_HOME` or resolved `javac` during compilation. `gradle_home` remains accepted for compatibility but has no effect on declaration loading. The default metadata generation derives from lock and verification bytes; it does not implement Gradle's time-based refresh. `dependencyLocking { lockAllConfigurations() }` activates standard `gradle.lockfile` pins. `lockMode = LockMode.STRICT` requires state for `compileClasspath`; DEFAULT without that configuration's state selects without pins. Inactive locking ignores leftover lock state. Optional `lock_mode = "locked"` or `"update"` overrides that choice without writing source files.

External requirements require native verification metadata. Empty configurations can compile without it. Compilation waits only for its settled compile classpath, not runtime-only dependencies.

## What gets built

`compileJava` compiles `src/main/java` into a deterministic classes-only archive. It does not process Java resources, apply JAR settings, run tests or prepare a runtime classpath, so keep using Gradle for those tasks. It also does not run annotation processors. Generate those sources into `src/main/java` first, or keep compiling the project with Gradle.

A project with a `module-info.java`, or with sources that resolve outside the project directory, fails to load. Source files do not need to be UTF-8, but Gradle scripts and configuration files do. A dependency that selects an Android archive fails, because `javac` cannot read the classes inside it. Use a JAR variant, or an [`android_library`](/reference/prelude/android_library) target.

## Can Struo use a Gradle remote build cache?

Struo doesn't read or write Gradle task results. For supported Java projects,
`struo build compileJava` runs `javac` directly and caches the result in Struo.
To reuse those classes across machines, [share a Struo cache](/guide/infrastructure#share-results-across-machines).
For tasks you still run with Gradle, configure [Gradle's build cache](https://docs.gradle.org/current/userguide/build_cache.html) separately.

## Supported declarations

### Plugins and repositories

Struo reads the `java` and `java-library` plugin IDs, Groovy `apply plugin:` for those IDs, and the Kotlin DSL `java` and backtick `java-library` accessors. Repositories can be `mavenCentral()`, `google()`, and Maven repositories whose URLs use assignments, local values, interpolation and conditions. URLs may be credential-free HTTPS or paths relative to the declared project, including spaces and reserved characters; paths escaping the project are rejected. Later URL assignments replace earlier values. Comments and multiline call arguments are supported; multiline strings are not.

### Java compiler options

Default compilation targets Java 17. You can set a Java 17 toolchain, source and target compatibility from Java 6 through 17, `options.release`, encoding, debug information, warnings, deprecation and verbose output. Configure the compile task with Groovy `tasks.named('compileJava') { ... }` or the typed Kotlin `tasks.compileJava { ... }` accessor. Kotlin release configuration uses `options.release.set(11)`. These callbacks run after project configuration and preserve captured local values.

Expressions can use local values, arithmetic, conditionals and Java version constants. `JavaVersion.VERSION_11` is not the integer `11`: you can compare it for equality and assign it to source or target compatibility, but using it in a string, in arithmetic or in an ordering comparison fails.

### Dependencies

Declare Maven coordinates in the standard Java dependency configurations. Declarations can use local values, string interpolation and conditionals. Library accessors such as `libs.example.core` read the default version catalog, including referenced versions. Catalog bundles and custom catalogs are not supported, so list each library separately.

Rich dependency and constraint versions support `require`, `strictly`, `prefer` and `reject`; constraints do not activate components. Version mutations follow declaration order: version setters clear previous rejections, `require` clears strictness, and each `reject` replaces the rejected-version list. Dependency exclusions accept named `group` and `module` arguments; an omitted field matches every value. Duplicate rules do not accumulate.

### Configurations

Java configurations support `create`, `getByName`, `extendsFrom`, per-configuration dependency locking, `defaultDependencies` and `withDependencies`. Requested configurations realize their dependency callbacks, including inherited configurations, before compiler tasks. Defaults run only while the configuration's direct nonconstraint dependency set is empty; inherited dependencies do not suppress defaults. `afterEvaluate` runs before `gradle.projectsEvaluated`, and both precede dependency realization. Callbacks of configurations you do not request never run.

`copyRecursive()` copies inherited dependencies without following later changes. Copying a configuration that still has dependency callbacks fails, and so does changing inheritance or adding callbacks after its dependencies are resolved.

### Settings

Struo reads `rootProject.name`, ordered `pluginManagement` repositories and `dependencyResolutionManagement` repositories. Settings repositories can be `google()`, `mavenCentral()`, `gradlePluginPortal()` and explicit Maven URLs. The default `RepositoriesMode.PREFER_PROJECT` uses the entire project repository list when nonempty, otherwise the settings list. `PREFER_SETTINGS` uses only the settings list, even when empty; ignored project repositories are not appended as fallbacks. `FAIL_ON_PROJECT_REPOS` rejects project repository declarations. Set the mode with `dependencyResolutionManagement { repositoriesMode.set(RepositoriesMode.PREFER_SETTINGS) }` or assign the enum to `repositoriesMode`; the last supported assignment wins. This policy concerns dependency repositories, not plugin repositories.

## Fix a `gradle_dsl_unsupported` error

Struo reports `gradle_dsl_unsupported` with the file and declaration when a script runs an operation it does not read. It never runs Gradle instead, and it does not return a partial graph. Common causes are:

- Kotlin or Android plugins, plugins with a version, settings plugins, `buildSrc` and applied scripts;
- a settings file that includes other projects or selects another root build file;
- custom tasks or task actions, compiler argument providers, custom source directories and other compilers.

Remove the declaration, keep building that project with Gradle, or declare explicit targets such as [`gradle_java_compile`](/reference/prelude/gradle_java_compile) with [`gradle_dependencies`](/reference/prelude/gradle_dependencies). In `gradle_dependencies`, `metadata_mode = "native"` reads scripts the same way and fails on the same declarations; the `declared` and `repository` modes do not read scripts.

A Kotlin DSL script that loads can still contain errors that Gradle would report, because Struo does not check names and types in branches that do not run. Run Gradle to validate the script itself.

To update the lockfile from Struo, use [`gradle_dependencies`](/reference/prelude/gradle_dependencies#explicit-lock-updates) with explicit requirements. This target cannot propose lockfile changes.
