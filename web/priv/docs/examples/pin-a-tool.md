# Pin a script's tool

Two people can run the same script and get different output because their copies of a tool differ. Here a script reads JSON with [jq](https://jqlang.org/), and Struo downloads the version you pinned. You don't need jq installed.

## Pin the version

This example downloads jq from GitHub. On Linux, install [Bubblewrap](https://github.com/containers/bubblewrap) first, because Struo uses it to keep other installed tools out of the script's reach. With [Struo installed](/guide/getting-started#installation), run these blocks in the same shell.

```sh
cd "$(mktemp -d)" || exit 1
cat > struo.star <<'EOF'
github_release(name = "jq", repository = "jqlang/jq")
EOF
struo lock
cat struo.lock/tools/jq.toml
```

`struo lock` picks a release and writes its version and checksums to `struo.lock/tools/jq.toml`. In a real project you commit that file.

## Use it in a script

```sh
echo '["Ada", "Zoe"]' > entries.json
cat > last.sh <<'EOF'
#!/usr/bin/env -S struo exec -- sh
# struo tool "jq"
# struo input "entries.json"
# struo output "last.txt"
"$JQ_ROOT/jq" --raw-output 'last' entries.json > last.txt
EOF
struo exec -- sh last.sh
cat last.txt
```

It prints `Zoe`. `JQ_ROOT` is the directory holding the pinned copy, and its name comes from the target's name in `struo.star`.

Because the tool is part of what Struo compares, pinning a newer jq runs the script again. So does editing `entries.json`.

## Read next

- [Tools](/guide/tools): use Node.js, npm commands and programs from other sites, and give the same pinned tool to a target.
- [Find a missing input](/examples/missing-input): check that a script declares every file it reads.
