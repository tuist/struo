# `test_suite`

Run a set of tests under one name.

## Description

`struo test` on the suite runs every target in `tests`, including the tests of
suites it lists. A target that depends on the suite depends on those tests.
The tests run as one schedule, as with `struo test --all`.

Without `tests`, the suite holds every test of its package, that is every
target whose kind has a `test` capability, except tests whose `labels`
include `manual`. `tags` then keeps only the tests whose `labels` hold every
plain or `+` entry and none of the `-` entries, as Bazel's `test_suite` does
with tags. The filter applies to the tests the suite holds directly: a suite
listed in `tests` keeps all of its own tests, and an explicitly listed
`manual` test stays when it matches.

For `rust_test`, the suite also matches `size`. For example, `tags = ["small",
"-flaky"]` selects small tests without the `flaky` label. An omitted size
counts as `medium`. You don't need to repeat it in `labels`.

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `tests` | list&lt;string&gt; | no | Test targets or other suites, such as `./unit_test`. Empty takes every test of the package not labeled `manual` |
| `tags` | list&lt;string&gt; | no | Label filters, such as `["small", "-flaky"]` |

`tests` and `tags` are not configurable.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `tests` | any target | The targets named in `tests`, or the package's tests when it is empty, after the `tags` filter |

## Providers and capabilities

The suite emits no providers and exposes `build` with the `default` output
group.

## Example

```python
test_suite(name = "all_tests", tests = ["./greeting_test", "./length_test"])

# Every test of the package labeled `unit` and not `slow`.
test_suite(name = "quick", tags = ["unit", "-slow"])
```
