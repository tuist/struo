# Restore a cached file

If a script's inputs stay the same, Struo can restore a missing output from the [local cache](/guide/local-execution/local-cache). Here the script sorts a list of names.

## Create the file

Run these blocks in the same shell with [Struo installed](/guide/getting-started#installation).

```sh
cd "$(mktemp -d)" || exit 1
printf 'Zoe\nAda\n' > names.txt
cat > sort.sh <<'EOF'
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "sorted.txt"
LC_ALL=C sort names.txt > sorted.txt
EOF
struo exec -- sh sort.sh
cat sorted.txt
```

You should see `Ada` followed by `Zoe`. The [script headers](/reference/prelude/script_file#script-headers) tell Struo which file to check and which one to save.

## Remove only the output

```sh
mv sorted.txt original.txt
struo exec -- sh sort.sh
cmp original.txt sorted.txt
```

Look for a cache hit. `cmp` should print nothing and exit successfully. Matching files alone don't prove that Struo skipped the script, so check the cache status too.

## Change the input

```sh
printf 'Bo\n' >> names.txt
struo exec -- sh sort.sh
cat sorted.txt
```

The result should now read `Ada`, `Bo`, `Zoe`, one per line. Struo can reuse a result for this longer list if you've run the example before. If `Bo` is missing, check the [declared inputs](/guide/scripted#list-everything-that-changes-the-result).
