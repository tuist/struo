# Struo Ruby Software Development Kit

`struo` stores files and results in a Struo cache, builds graphs, and runs commands
on remote execution providers. It loads the same native Struo library used by the
other language libraries.

```ruby
require "struo"

cache = Struo::Cache.new
digest = cache.put_blob("hello")
bytes = cache.get_blob(digest)

raise unless bytes == "hello"
```

The gem looks for a bundled native library under `prebuilds/`. Set
`STRUO_LIBRARY_PATH` to load a custom `libstruo` build.

Use `Struo::Cache.new(workspace_root:)` to share the effective provider
configured for a repository, or `local_cache_root:` for isolation. Add
`infrastructure:` to pass providers and their credentials at run time. Use
`put_file` and `get_blob_to_file` for large payloads. `Struo::ActionKey` builds
a stable digest from ordered, labeled inputs.

`Struo::Graph` builds targets and what they depend on. `Struo::Compute` runs one
command:

```ruby
targets = Struo::Graph.new("/srv/jobs/42")
                      .target(:genrule, "sorted", srcs: ["words.txt"], outs: ["sorted.txt"], cmd: "sort $< > $@")
                      .build(remote: true) { |event| p event }
```

See the [Ruby SDK guide](https://struo.run/docs/guide/sdk/ruby).
