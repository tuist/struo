# Trace a script dependency

When two [scripts are connected](/guide/scripted#connect-scripts), the second one can reuse its result even if the first runs again. Here the first script sorts names and the second removes duplicates.

## Run the last script

With [Struo installed](/guide/getting-started#installation), run these blocks in the same shell. The `needs` header makes the sorted file an input to `unique.sh`.

```sh
cd "$(mktemp -d)" || exit 1
printf 'Zoe\nAda\nZoe\n' > names.txt
cat > sort.sh <<'EOF'
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "sorted.txt"
LC_ALL=C sort names.txt > sorted.txt
EOF
cat > unique.sh <<'EOF'
#!/usr/bin/env -S struo exec -- sh
# struo needs "./sort.sh"
# struo output "unique.txt"
LC_ALL=C uniq sorted.txt > unique.txt
EOF
chmod +x sort.sh unique.sh
./unique.sh
cat unique.txt
```

You should see `Ada` and `Zoe` once each. Struo produced `sorted.txt` first, even though you only asked for `unique.sh`.

## Rearrange the names

```sh
cp sorted.txt before.txt
printf 'Ada\nZoe\nZoe\n' > names.txt
./unique.sh
cmp before.txt sorted.txt
```

The original input changed, but `cmp` should report no difference. Look for a cache hit. The status describes the final script, `unique.sh`. It doesn't tell you whether Struo ran `sort.sh` or restored an earlier result. If `unique.sh` runs again, check whether it also declares `names.txt` as an [input](/reference/prelude/script_file#script-headers).

## Add a new name

```sh
printf 'Bo\n' >> names.txt
./unique.sh
cat unique.txt
```

This time the sorted file changes. The final list should contain `Ada`, `Bo` and `Zoe`.
