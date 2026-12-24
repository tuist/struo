# Struo for Elixir

Build graphs on remote execution providers from an Elixir service, run single commands
there, and store files and results in a [Struo](https://struo.run) cache.

```elixir
def deps do
  [
    {:struo, "~> 4.5"}
  ]
end
```

The package downloads a prebuilt library when it compiles, so you don't need Rust.

```elixir
graph =
  Struo.Graph.new("/srv/jobs/42")
  |> Struo.Graph.target(:genrule, "words",
    srcs: ["words.txt"],
    outs: ["sorted.txt"],
    cmd: "sort $< > $@"
  )
  |> Struo.Graph.target(:genrule, "count",
    srcs: ["./words"],
    outs: ["count.txt"],
    cmd: "wc -l < $< > $@"
  )

{:ok, result} = Struo.Build.run(graph, remote: true)
result.targets["count"].outputs
```

`remote: true` uses the execution provider that the `struo.star` in the graph's directory
chooses. To pass a server and its credentials while your service runs instead, open a cache with
`Struo.Cache.open(infrastructure: ...)` and build with it. `Struo.Build.start/2` sends progress to the calling process instead of waiting, and a
build stops when that process exits.

Read the [Elixir SDK guide](https://struo.run/docs/guide/sdk/elixir) for progress events,
cancellation, memory use, and errors.

## Working on the package

Build the library from the root of the Struo repository and point the package at it:

```sh
mise exec -- cargo build -p struo-nif
cd packages/elixir
STRUO_NIF_PATH=../../target/debug/libstruo_nif.so mise exec -- mix test
```

On macOS, Erlang loads only libraries that end in `.so`, so copy `libstruo_nif.dylib` to
`libstruo_nif.so` first.
