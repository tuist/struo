---
title: Put downloaded tools in container images
date: 2026-12-25
---

`oci_layer` accepts tools declared with `github_release` and `http_release` in
`programs`. Before, the build stopped with "is not a regular file".

```starlark
github_release(name = "jq", repository = "jqlang/jq")

oci_layer(name = "jq_layer", dependencies = {"programs": ["jq"]})
```

The files of a tool stay together, so tools that need them, such as Node.js, also work.
See [Container images](/guide/graph/containers) for how to use the layer.
