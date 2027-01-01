# `gradle_dependencies`

A `gradle_dependencies` target downloads the Maven dependencies of a Gradle project for Kotlin, Java,
and Android targets that you declare yourself. It either imports the versions in `gradle.lockfile`, or
chooses versions from requirements you write down. It never runs Gradle and never changes your files.

## Example

This imports an existing lockfile:

```starlark
gradle_dependencies(
    name = "deps",
    srcs = [
        "gradle.lockfile",
        "gradle/verification-metadata.xml",
        "gradle/libs.versions.toml",
    ],
    configurations = ["compileClasspath", "runtimeClasspath"],
    repositories = ["https://repo.maven.apache.org/maven2"],
    artifacts = {"com.squareup.okio:okio": ""},
)

kotlin_jvm_library(
    name = "app",
    srcs = ["src/main/kotlin/**/*.kt"],
    dependencies = {
        "provided_deps": ["./deps.configuration.compileClasspath"],
        "runtime_deps": ["./deps.configuration.runtimeClasspath"],
    },
)
```

A target for each configuration, named `<owner>.configuration.<configuration>`, holds its JARs.

Print the complete starter, with its source files:

```sh
struo query example gradle_dependencies gradle-dependencies-minimal
```

## Attributes

These apply in every mode:

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `configurations` | list&lt;string&gt; | no | all in the lockfile | Gradle configurations to make available |
| `lockfile` | string | no | `gradle.lockfile` | Path of the lockfile, relative to the package |
| `verification_metadata` | string | no | `gradle/verification-metadata.xml` | Path of Gradle's file with checksums |
| `catalog` | string | no | `gradle/libs.versions.toml` | Path of the version catalog. List it in `srcs` when `requirements` or `libraries` use it |
| `repositories` | list&lt;any&gt; | no | Maven Central, Google | Repository URLs, in order. With `metadata_mode = "repository"`, also records with content filters |
| `java_home` | string | no | empty | Accepted without effect |
| `gradle_home` | string | no | empty | Accepted without effect |

These apply when you import a lockfile, and fail together with `requirements`:

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `artifacts` | map&lt;string,string&gt; | no | `{}` | JAR to use for each `group:name`. An empty string means the module has none |
| `artifact_urls` | map&lt;string,list&lt;string&gt;&gt; | no | `{}` | URLs for `group:name:version/file`, when the repository uses another file name |
| `libraries` | list&lt;string&gt; | no | `[]` | Catalog names whose exact version has to match the lockfile. Doesn't change what is downloaded |

These choose versions from requirements:

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `requirements` | map&lt;string,list&lt;any&gt;&gt; | no | `{}` | What each configuration needs. See [write requirements](#write-requirements). Setting it turns this mode on |
| `metadata_mode` | string | no | `declared` | Where metadata comes from: `declared` files, a `repository`, or `native` for a Gradle script |
| `metadata_refresh` | string | no | empty | Required with `repository` and `native`. Change this value to ask the repositories again instead of reusing saved answers |
| `metadata_cache_only` | bool | no | `false` | Use saved answers only, and fail when one is missing |
| `module_metadata` | map&lt;string,string&gt; | no | `{}` | Gradle `.module` file for each `group:name:version`, for `declared`. List them in `srcs` |
| `pom_metadata` | map&lt;string,string&gt; | no | `{}` | POM for each `group:name:version`, with its parents and imported BOMs, for `declared`. List them in `srcs` |
| `configuration_attributes` | map&lt;string,any&gt; | no | `{}` | Gradle attributes that each configuration asks for, such as `org.gradle.usage` |
| `lock_mode` | string | no | `locked` | `locked` keeps the versions in the lockfile and fails when it doesn't fit. `update` ignores them |
| `lock_proposal` | bool | no | `false` | Create a [`<owner>.lock-update`](#explicit-lock-updates) target that proposes a lockfile. Needs `lock_mode = "update"` |
| `remove_configurations` | list&lt;string&gt; | no | `[]` | Configurations to remove from the proposed lockfile |
| `verification_additions` | map&lt;string,any&gt; | no | `{}` | SHA-256 checksums you checked, by module and file name, to add to the verification file |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `gradle_classpath` | Set by Struo to the configurations |

## Providers and verbs

The target emits `gradle_dependencies`. Its verb is `build`, without named output groups.

Each module is a [`maven_artifact`](/reference/prelude/maven_artifact) target, and each configuration a
[`gradle_classpath`](/reference/prelude/gradle_classpath) target. Depend on the configuration you need.
It is ready when its own JARs are, while others still download.

## Import a lockfile

Without `requirements`, Struo uses the versions in `gradle.lockfile` and the checksums in
`gradle/verification-metadata.xml`. List both in `srcs`.

To write them, run Gradle tasks that use the dependencies, such as compiling and testing. A dependency
report may not download the JARs that the verification file has to list.

The lockfile holds versions and nothing about how modules depend on each other, which JAR Gradle
chose, or the order of the classpath. Struo therefore sorts each classpath by coordinates, and uses the
JAR when the verification file lists exactly one for a module. When it lists several, name the right
one in `artifacts`. When configurations need different ones, declare a target for each. For a platform or
another module without a JAR, set an empty string, after you checked that in Gradle. A verification
file that lists only the POM isn't proof of that.

## Archives and checksums

Each module gives one JAR or one AAR. An AAR can contain classes, `libs/*.jar` files, assets, and native
libraries for known Android architectures. One with resources, consumer rules, manifest entries to merge,
or other files fails with `gradle_aar_contents_unsupported`; build the code that uses it with Gradle.

Each file needs exactly one SHA-1, SHA-256, or SHA-512 checksum in lowercase. Signatures, alternative
checksums, several algorithms for one file, and repeated settings in the verification file fail. Correct
the file with Gradle and try again.

Locks of the build script's own classpath aren't read. Use exact release versions, because dynamic
versions, version ranges, and timestamped snapshots aren't supported.

JARs stay as they are, with their signatures and service files. Here the repositories are mirrors,
tried in order, because the checksum already says which file it has to be.

## Affected tests

Changing the lockfile, the verification file, or a metadata file selects every test that depends on these
dependencies. Files that stay the same still come from the cache.

## Choose versions from requirements

With `requirements`, Struo chooses versions and variants itself, as Gradle would, and downloads the
files only after every version is final. This reads metadata from a repository:

```starlark
gradle_dependencies(
    name = "deps",
    srcs = ["gradle.lockfile", "gradle/verification-metadata.xml"],
    metadata_mode = "repository",
    metadata_refresh = "reviewed-metadata-1",
    requirements = {"runtimeClasspath": ["example:library:1.0"]},
    configuration_attributes = {
        "runtimeClasspath": {"org.gradle.usage": "java-runtime"},
    },
    repositories = ["https://repo.maven.apache.org/maven2"],
)
```

`configuration_attributes` and the requirements have to be complete, because Struo doesn't read them
from a script in this mode.

### Write requirements

An entry of `requirements` is one of:

- coordinates, such as `"example:library:1.0"`;
- a record with `group`, `module`, and `version`, where `version` can have `requires`, `strictly`,
  `prefers`, and `rejects`;
- `{"library": "alias"}` or `{"bundle": "alias"}`, from the version catalog. Catalog versions can use
  `version.ref` and exact `require`, `strictly`, `prefer`, and `reject`.

To limit a version without adding the module, set `constraint` to `True` in a record:
`{"group": "example", "module": "library", "version": {"requires": "2.0"}, "constraint": True}`. It applies
to direct and transitive dependencies. Such a record can have `group`, `module`, `version`, and `reason`.

### Repository metadata

Struo reads POMs with their parents and imported BOMs, and Gradle module metadata when a POM points to
it. It checks each file it uses against its own checksum in the verification file, unless that file sets
`<verify-metadata>false</verify-metadata>`. A POM that only points to Gradle metadata, or a module read
only to find a parent, needs no checksum of its own.

A file can have 4 MiB. Struo tries the next repository only after a 404. Redirects and other errors
fail. The files of a module come from the repository where Struo found it. Repository records can filter
by content and say whether to read POMs or Gradle metadata. Finding a module by its JAR alone isn't
supported.

The cache has to support [retained answers](/reference/infrastructure/cache#retained-answers), which many
HTTP caches don't. Queries and affected-test selection reuse the answers without contacting a repository.
If a saved answer lost its content, the build fails and doesn't choose again.

Each configuration is resolved on its own and can finish while another waits. Nothing is downloaded for
a version that loses to another.

### Declared metadata

This works without a network:

```starlark
gradle_dependencies(
    name = "deps",
    srcs = ["metadata/*.module", "gradle/verification-metadata.xml"],
    lock_mode = "update",
    requirements = {"runtimeClasspath": ["example:library:1.0"]},
    module_metadata = {"example:library:1.0": "metadata/library-1.0.module"},
    configuration_attributes = {
        "runtimeClasspath": {"org.gradle.usage": "java-runtime"},
    },
)
```

List the metadata of every version that Struo could choose, including those of transitive dependencies
and the versions that lose a conflict. Each configuration ends up with one version of a module, and two
configurations can have different ones.

### POMs

For a module without a `.module` file, `pom_metadata` names its POM. Struo finds parents by coordinates
and ignores `relativePath`. It applies inherited dependencies and properties, and imported BOMs, where
the first import wins. Used as a library, a POM gives versions, scopes, and exclusions. With
`org.gradle.category = "platform"` it gives only constraints, without a JAR. A library with `pom`
packaging still needs a JAR.

Struo tells `java-api` from `java-runtime`, and leaves out optional, provided, test, and system
dependencies, as Gradle does with its JVM plugins. An exclusion applies only along the path it is on, so a
module stays when another path needs it. A missing group or artifact in an exclusion means `*`, and an
empty exclusion does nothing.

Of the profiles in a POM, Struo applies those that Gradle would: profiles that are active when a property
is missing, or else those active by default. Relocation, and dependencies with a classifier or a type
other than `jar`, fail; use Gradle module metadata for them. In `declared` mode, a POM that points to
Gradle module metadata needs that file in `module_metadata` too. POMs and verification files can't use
DTDs or external entities.

### Versions, variants, and checksums

`strictly` replaces `requires` in the same record. Strict versions and rejections are checked against the
version that wins, so rejecting one that loses doesn't fail. Without a required version, Struo chooses
the highest preferred one that isn't rejected. A module that doesn't state its status counts as
`integration`.

Struo checks `.module` files and POMs against the verification file before it reads them. Each needs one
SHA-256 checksum. `<verify-metadata>false</verify-metadata>` turns off this check, and never the one for
JARs. File names and URLs come from the chosen variant, and a checksum there that disagrees fails. The
classpath follows the order of the dependencies. That order isn't confirmed to match Gradle's in every
case when POMs are involved.

With `lock_mode = "locked"`, `gradle.lockfile` has to list the configuration, and a missing or extra
module fails. `update` ignores the old versions, still checks files against the verification file, and
changes neither file.

Struo chooses between variants like Gradle, by category, usage, JVM version, library elements, bundling,
and JVM environment. It takes the highest JVM version that isn't above the one you ask for. A request
for an API can get a runtime variant, and a request for classes or resources can get a JAR. Without a
category, libraries come before platforms. Rules for your own attributes aren't read.

Each variant can have one JAR or AAR, and an AAR needs Gradle module metadata. Dynamic versions and
ranges, custom artifact verbs, redirects, other rules for dependencies, and variants with
`org.gradle.plugin.api-version` fail with a diagnostic. Dependencies that keep changing each other's
version fail with `gradle_resolution_cycle_unsupported`.

### Native declarations

With `metadata_mode = "native"`, Struo takes the requirements, repositories, and attributes from a Gradle
script, without running Gradle or needing Java. List one build script and its settings file in `srcs`, set
`configurations` to Java classpaths, and set `metadata_refresh`. You can't set the requirements yourself in this mode.

Struo reads the same scripts as [`gradle_workspace`](/reference/prelude/gradle_workspace), and fails with
`gradle_dsl_unsupported` at anything else. A custom configuration has to exist and be resolvable. Kotlin
and Android plugins, and builds with several projects, fail.

Locking can be turned on for single configurations or with
`dependencyLocking { lockAllConfigurations() }`, in the `DEFAULT` or `STRICT` mode and with the standard
`gradle.lockfile`. Ignored dependencies and other lock files aren't supported, and `lockfile` can't replace
an active lock. With `lock_mode = "locked"`, the lockfile needs an entry for each configuration, such as
`empty=` for one without dependencies. Proposing a lockfile isn't supported in this mode.

## Explicit lock updates

With `declared` or `repository` metadata, set `lock_mode = "update"` and `lock_proposal = True`, then build
`<owner>.lock-update`. It writes a new `gradle.lockfile` and a `proposal.json` to its output directory and
leaves your files alone. Check the proposal, and run the same command without `--check` to apply it:

```sh
struo edit sources --file <proposal> --outputs <target-output-directory> --check
```

The proposal replaces only the configurations you chose. It can't be applied when the lockfile, the
verification file, the catalog, or a metadata file changed after it was made. List an existing lockfile in
`srcs`. `remove_configurations` removes the configurations you name and works without `requirements`.
Removing the last one deletes the file.

`verification_additions` adds checksums that you checked, for example
`{"g:lib:1": {"lib-1.jar": {"sha256": "<64 hex digits>"}}}`. The proposal then contains both files.
Everything else in the verification file stays, though its formatting can change. You can't replace a
checksum this way, and Struo never trusts a file only because it downloaded it. List an existing
verification file in `srcs`. When there is none, its directory has to exist before you apply the
proposal.
