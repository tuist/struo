# `kotlin_jvm_test`

A `kotlin_jvm_test` compiles Kotlin or Java test sources and runs the tests in them on this
computer's Java runtime. Declare one for each group of tests you want to run, cache, and select
together.

## Example

```starlark
kotlin_jvm_test(
    name = "GreetingTests",
    srcs = ["src/test/kotlin/**/*.kt"],
    deps = ["./Greeting"],
    dependencies = {"runtime_deps": ["./TestRuntime"]},
    labels = ["unit"],
    test_class = "dev.struo.greeting.GreetingTest",
)
```

`struo test GreetingTests` runs every selected method. Pass a `Class#method` value in
`test_class` or `args` for a narrower run. Struo runs the selected methods of a target once and
in one place. To spread a slow suite, split it into several targets.

Print the complete starter, with its source files:

```sh
struo query example kotlin_jvm_test kotlin-jvm-test-minimal
```

`kotlin-jvm-mixed-java` is a second starter, with Kotlin and Java tests in one target.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `test_framework` | string | no | `reflection` | `reflection` for convention-based tests, `junit4` for native JUnit 4 execution, or `junit5` for the JUnit Platform |
| `coverage_per_test` | bool | no | `false` | Measure each exact execution unit with JaCoCo |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product Java or Kotlin source globs required in the class-file universe |
| `jacoco_agent` | string | no | empty | Package-relative JaCoCo runtime agent JAR |
| `jacoco_cli` | string | no | empty | Package-relative matching JaCoCo command-line JAR |
| `test_class` | string | no |  | Fully qualified class or `Class#method` filter |
| `args` | list&lt;string&gt; | no | `[]` | Additional class or `Class#method` filters |
| `jvm_flags` | list&lt;string&gt; | no | `[]` | Flags passed to the Java virtual machine before the test classpath. Tests run with `-ea`, as in Gradle; pass `-da` to disable assertions |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables applied before `test_env` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names to inherit |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Environment variables applied last |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed during test discovery |
| `timeout_ms` | integer | no |  | Optional test timeout in milliseconds |
| `java` | string | no | host tool | Override the Java runtime path |
| `javac` | string | no | host tool | Override the Java compiler used for Java sources and the generated runner |

The [attributes of `kotlin_jvm_library`](/reference/prelude/kotlin_jvm_library#attributes) also
apply, except `manifest`, `jar`, `resource_dirs`, `versioned_java_sources`, and
`java_module_name`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `kotlin_jvm_library`, `java_library` | Libraries used for compilation and runtime |
| `associates` | `kotlin_jvm_library` | Friend modules whose internal declarations are visible during compilation |
| `exported_deps` | `kotlin_jvm_library`, `java_library` | Libraries propagated to compile and runtime classpaths |
| `provided_deps` | `kotlin_jvm_library`, `java_library` | Libraries available only while compiling |
| `runtime_deps` | `kotlin_jvm_library`, `java_library` | Libraries available only while running tests |

## Providers and verbs

The target emits `kotlin_jvm_test` and `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |
| `metadata` | none |

`test-discovery` lists the tests without running them. `struo query affected-tests` uses
`metadata` to find the files the target reads besides `srcs`.

## Outputs

| Output | Location |
| --- | --- |
| Normalized results | `.struo/out/<target>/test/test_results.json` |
| Test log | `.struo/out/<target>/test/kotlin-jvm-test.log` |
| Native results | `.struo/out/<target>/test/native_results.txt` |

## Choose a test framework

`test_framework` decides how Struo finds and runs the tests.

### reflection

The default runner needs no test framework. It runs methods without parameters whose names begin
with `test`, and methods with the `org.junit.Test` annotation from
[JUnit](https://junit.org/junit5/) or the `kotlin.test.Test` annotation when their libraries are
on the classpath. It ignores setup and teardown methods and does not run parameterized tests.
Use `junit4` or `junit5` for tests that need them.

Struo finds tests in top-level classes and static nested classes. Inherited public test methods
run on the concrete class, and an overridden method runs once. Anonymous, local, abstract, and
non-static inner classes are not test classes of their own. Methods or classes annotated with
`org.junit.Ignore` or `kotlin.test.Ignore` are reported as skipped. Struo neither calls them nor
initializes ignored classes.

### junit4

Struo runs the annotated tests through JUnit 4. Declare JUnit 4 and its runtime dependencies on
the target's runtime classpath. Inherited setup and teardown, class lifecycle, rules, expected
exceptions, assumptions, and `@RunWith` runners work as JUnit defines them, including
parameterized tests. Methods that only follow the `test` naming convention are not JUnit tests.

Each case has its own result:

- A failed assumption is reported as skipped.
- A failure in setup or teardown is reported as failed.
- An invalid annotated method is reported through JUnit's own initialization failure.
- A class annotated with `@Ignore` reports each of its test methods, or each parameterized case,
  as skipped, matching JUnit's own counts, without initializing the class.

`Class#method` selects all parameter values. `Class#method[0]` selects one parameterized case
when the runner uses that name. Aggregate suites run their child classes once, and a filter that
names only the suite class selects all its children.

### junit5

Struo runs the tests on the JUnit Platform, as Gradle's `useJUnitPlatform()` does. Every engine
on the runtime classpath runs, such as Jupiter, or Vintage for JUnit 4 tests. Declare the
engines, the JUnit Platform launcher, and their dependencies on the target's runtime classpath.
Tests may run in parallel through JUnit's own configuration.

Results use these names:

| Test | Name |
| --- | --- |
| Method | `Class.method` |
| Method of a nested class | `Outer$Inner.method` |
| Overloaded method | `Class.method(org.junit.jupiter.api.TestInfo)` |
| Jupiter parameterized or dynamic test | `Class.method[2]`, one case per invocation, numbered from 1 |
| Vintage parameterized test | `Class.method[0]`, as in JUnit 4 |
| Test from an engine that does not report a method | its display names below the class, joined with `/` |

A disabled class reports each of its tests as skipped. A failure in class-level setup or
teardown is reported as a failed `Class.classMethod` case, and an aborted class reports its
tests as skipped.

A class filter also selects nested classes. `Class#method` selects every invocation of a
parameterized or dynamic test, and `Class#method[2]` selects only that Jupiter invocation.
`Class#method` filters need tests known at discovery, so they do not find tests from engines
that register them while they run, such as Kotest.

## Coverage-assisted Selection

Struo can measure which product files each test reaches and use that to select tests. Set
`coverage_per_test = True`, list the product files in `coverage_sources`, and give the
package-relative paths of two matching JaCoCo JARs in `jacoco_agent` and `jacoco_cli`. The
JaCoCo release must support your class-file version. The collector requires Linux, Python 3, and
strace.

Coverage measures classes compiled by targets in the graph. It does not measure classes from
`java_import`, `classpath`, and `runtime_classpath` JARs, so a target must compile each file in
`coverage_sources`.

Struo lists the tests without running their bodies, then runs each one with its own JaCoCo
profile. Product files that no test reaches stay in the record. Coverage runs bypass the action
cache. Coverage is incomplete when a test has a duplicate name, reports extra cases, starts a
subprocess, fails, or is skipped, or when instrumentation is missing. A change to test sources
or configuration always selects the target.

What counts as one test depends on the framework:

- JUnit 4 parameterized cases are measured one by one under their own names. An aggregate suite
  does not stand in for its tests.
- A Jupiter parameterized or dynamic test is measured as one unit, `Class.method`.
- Each Vintage parameterized case is its own unit.
- A failure in JUnit 5 class-level teardown is attached to each unit's log without failing a
  unit that passed.
- Engines that register tests while they run, such as Kotest, are reported as unresolved.
