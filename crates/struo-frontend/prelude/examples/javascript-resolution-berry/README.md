# Berry graph resolution

Install the native cache encoder, then build the graph:

```sh
npm install --no-save --prefix .struo/tools @yarnpkg/cli-dist@4.19.0
struo build dependencies
```

Struo selects dependencies and writes the proposed native lock as a build
output. Yarn only converts selected, integrity-verified tarballs into native
cache archives. `struo build archive` builds the standalone pinned archive
example without registry metadata selection. The source lock remains unchanged
until you apply the proposal:

```sh
struo edit sources --file .struo/out/js.lockfile/source-proposal.json --outputs .struo/out/js.lockfile
```

Reuse `metadata_generation` for offline replay with the same cache. Change it
when you authorize a new registry observation. Use a local cache, a shared
filesystem object store, Tuist or a Remote Execution API cache; HTTP caches
cannot hold registry metadata.
