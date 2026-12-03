# `gradle_workspace`

Load supported single-project Gradle Java declarations from Groovy or Kotlin DSL scripts. Struo evaluates supported declarations, selects and fetches classpaths through graph actions, and invokes `javac` for compilation. Graph loading does not invoke Gradle or Java. This bounded interpreter does not yet replace general dynamic Gradle integration.

## Usage

Native `build.gradle` or `build.gradle.kts` discovery exposes `compileJava` without requiring a Gradle installation. Install Java 17 and `javac` to compile, then run `struo build compileJava` from the project directory. Struo does not invoke native wrappers or user-home init scripts.

When scanning from an enclosing workspace, automatic Gradle discovery does not create independent targets for build scripts under `node_modules`.

An explicit `react_native_android_application` target owns the Gradle scripts matched by its `srcs` after subtracting `exclude_srcs`. Automatic discovery leaves those scripts to the application target, while excluded and unrelated Gradle projects remain discoverable.

Kotlin DSL scripts configuring Java plugins are supported within the limits below. Kotlin JVM, Multiplatform and Android plugins are rejected, including builds mixing those plugins with Java. No partial Java graph is returned for an unsupported plugin.

An explicit seed can supply toolchain homes or an authorized metadata refresh:

```toml
[[target]]
name = "gradle"
kind = "gradle_workspace"
[target.attrs]
resolver_inputs = ["*.gradle", "*.gradle.kts", "gradle.properties", "gradle.lockfile", "gradle/*.toml", "gradle/verification-metadata.xml", "src/**/*.java"]
metadata_refresh = "reviewed-update-2"
```

`java_home` defaults to `JAVA_HOME` or resolved `javac` during compilation. `gradle_home` remains accepted for compatibility but has no effect on declaration loading. The default metadata generation derives from lock and verification bytes; it does not implement Gradle's time-based refresh. `dependencyLocking { lockAllConfigurations() }` activates standard `gradle.lockfile` pins. `lockMode = LockMode.STRICT` requires state for `compileClasspath`; DEFAULT without that configuration's state selects without pins. Inactive locking ignores leftover lock state. Optional `lock_mode = "locked"` or `"update"` overrides that choice without writing source files.

External requirements require native verification metadata. Empty configurations can compile without it. Compilation waits only for its settled compile classpath, not runtime-only dependencies. The output is a deterministic classes-only archive.

## Limits

This bounded declaration reader supports `java` and `java-library` plugin IDs, Groovy `apply plugin:` for those IDs, Kotlin DSL `java` and backtick `java-library` accessors, Maven coordinates in standard Java dependency configurations, `mavenCentral()` and `google()`. Java project Maven repositories evaluate URL assignments, local values, interpolation and conditions. URLs may be credential-free HTTPS or paths relative to the declared project, including spaces and reserved characters; paths escaping the project are rejected. Later URL assignments replace earlier values. Comments and multiline call arguments are supported. Default compilation targets Java 17.

Java compiler configuration supports Java 17 toolchain declarations, source and target compatibility from Java 6 through 17, `options.release`, encoding, debug information, warnings, deprecation and verbose output. Configure the compile task with Groovy `tasks.named('compileJava') { ... }` or the typed Kotlin `tasks.compileJava { ... }` accessor. Kotlin release configuration uses `options.release.set(11)`. Task-provider callbacks run after project configuration and preserve captured local values; arbitrary task realization and custom task actions remain unsupported. Supported expressions include local values, arithmetic, conditionals and Java version constants.

Java version constants and compatibility properties retain their enum identity: `JavaVersion.VERSION_11` is not the integer `11`. They can be compared for equality and assigned to source or target compatibility. Enum interpolation, string conversion, arithmetic and ordering are unsupported and rejected rather than evaluated as integer operations.

For Java plugins, dependency declarations also evaluate local values, string interpolation and conditionals. Library accessors such as `libs.example.core` read the captured default version catalog, including referenced versions. Rich dependency and constraint versions support `require`, `strictly`, `prefer` and `reject`; constraints do not activate components. Version mutations follow declaration order: version setters clear previous rejections, `require` clears strictness, and each `reject` replaces the rejected-version list. Dependency exclusions accept named `group` and `module` arguments; an omitted field matches every value. Duplicate rules do not accumulate. Bundles and custom catalogs remain unsupported. This interpreter does not implement Kotlin's compile-time name and type validation, including validation of unexecuted branches, so it is not a general Kotlin DSL compatibility layer.

Java configurations support `create`, `getByName`, `extendsFrom`, per-configuration dependency locking, `defaultDependencies` and `withDependencies`. Requested configurations realize their dependency callbacks, including inherited configurations, before compiler tasks. Defaults run only while the configuration's direct nonconstraint dependency set is empty; inherited dependencies do not suppress defaults. `afterEvaluate` runs before `gradle.projectsEvaluated`, and both precede dependency realization. Unselected configuration callbacks remain unevaluated. `copyRecursive()` snapshots inherited dependencies without following later mutations; synchronous copies with pending dependency callbacks are rejected. Changes to inheritance or callback registration after realization are also rejected.

Settings evaluation preserves `rootProject.name`, ordered `pluginManagement` repositories and `dependencyResolutionManagement` repositories. Supported repository calls are `google()`, `mavenCentral()`, `gradlePluginPortal()` and explicit Maven URLs. The default `RepositoriesMode.PREFER_PROJECT` uses the entire project repository list when nonempty, otherwise the settings list. `PREFER_SETTINGS` uses only the settings list, even when empty; ignored project repositories are not appended as fallbacks. `FAIL_ON_PROJECT_REPOS` rejects project repository declarations. Set the mode with `dependencyResolutionManagement { repositoriesMode.set(RepositoriesMode.PREFER_SETTINGS) }` or assign the enum to `repositoriesMode`; the last supported assignment wins. This policy concerns dependency repositories, not plugin repositories. Settings project includes, directory relocation and build-file selection are evaluated into descriptors, but graph lowering rejects included projects and alternate root build files rather than returning an incomplete root-only graph.

Struo reports `gradle_dsl_unsupported` for executed operations or syntax outside this subset. It does not run Gradle as a fallback. Kotlin plugins, Android plugins, multiproject and composite builds, settings plugins, custom plugin resolution, custom plugins, applied scripts, arbitrary executable build logic, multiline strings, custom metadata rules and alternate repository policies are unsupported. Repository-mode provider conventions, finalization and arbitrary provider expressions remain unsupported. These restrictions also apply when you select `metadata_mode = "native"` on `gradle_dependencies`. Explicit declared/repository metadata modes retain their separate dependency-selection support.

The Java model exposes main compilation, not the Gradle `build` lifecycle: Java resources, configured JAR packaging, test execution and runtime products remain outside this graph. Annotation processors, module-info sources, generated sources, custom task actions, compiler argument providers, custom source paths and alternate compilers are unsupported. Sources and resources are inventoried as bytes with tracked digests, sizes and symlink observations, separately from evaluated UTF-8 configuration text. Binary resources and non-UTF-8 sources retain their membership; the compiler remains responsible for interpreting source bytes. Inputs resolving outside the package are rejected.

Selected AARs are rejected for native Java compilation, which does not extract their nested classes. Explicit Android graphs retain their separate AAR transformation support.

Struo captures declaration bytes during loading and emits the compilation and classpath targets without a native declaration action. Script-derived source publication remains unsupported. Use explicit [`gradle_dependencies`](/reference/prelude/gradle_dependencies) declarations for guarded lock proposals.
