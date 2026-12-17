# `test_suite`

Run a set of tests under one name.

## Description

`struo test` on the suite runs every target in `tests`, including the tests of
suites it lists. A target that depends on the suite depends on those tests.
The tests run as one schedule, as with `struo test --all`.

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `tests` | list&lt;string&gt; | yes | Test targets or other suites, such as `./unit_test` |

`tests` is not configurable.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `tests` | any target | The targets named in `tests` |

## Providers and capabilities

The suite emits no providers and exposes `build` with the `default` output
group. Unlike Bazel, a suite lists its tests explicitly and does not select
tests by `tags`.

## Example

```python
test_suite(name = "all_tests", tests = ["./greeting_test", "./length_test"])
```
