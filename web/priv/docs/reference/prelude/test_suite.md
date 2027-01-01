# `test_suite`

A `test_suite` runs a set of tests under one name. Declare one for a group of tests you often
run together, such as the quick ones.

## Example

```starlark
test_suite(name = "all_tests", tests = ["./greeting_test", "./length_test"])

# Every test of the package labeled `unit` and not `slow`.
test_suite(name = "quick", tags = ["unit", "-slow"])
```

```sh
struo test quick
```

Print the complete starter, with its source files:

```sh
struo query example test_suite test-suite-minimal
```

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `tests` | list&lt;string&gt; | no | Test targets or other suites, such as `./unit_test`. Empty takes every test of the package not labeled `manual` |
| `tags` | list&lt;string&gt; | no | Label filters, such as `["small", "-flaky"]` |

`tests` and `tags` don't accept `select()`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `tests` | any target | The targets named in `tests`, or the package's tests when it is empty, after the `tags` filter |

## Providers and verbs

The target emits no providers.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

## Which tests run

`struo test` on the suite runs every target in `tests`, including the tests of suites it lists,
in one schedule, as `struo test --all` does. A target that depends on the suite depends on those
tests.

Without `tests`, the suite holds every test of its package except those labeled `manual`. A test
is any target whose kind has a `test` verb.

`tags` then filters by `labels`, as Bazel's `test_suite` does. A test must have every plain or
`+` entry and none of the `-` entries. The filter applies to the tests that the suite holds
directly. A suite listed in `tests` keeps all its own tests, and a `manual` test that you list
stays when it matches.

For `rust_test`, `tags` also matches `size`, so `tags = ["small", "-flaky"]` selects small tests
without the `flaky` label. A test without a size counts as `medium`. You don't need to repeat
the size in `labels`.
