# `javascript_runtime_metadata`

A `javascript_runtime_metadata` target records the version of Node.js that a build uses, because npm
can choose package versions by it. [`javascript_dependencies`](/reference/prelude/javascript_dependencies)
creates one when it updates an npm lockfile. You don't declare it yourself.

It has no attributes.

To see a project that leads to one, print its starter:

```sh
struo query example javascript_runtime_metadata javascript-resolution-npm
```

## Providers and verbs

The target emits `javascript_resolution`. Its verb is `build`, with the `default` output group. It
writes the version to `body`, as JSON, without network access.
