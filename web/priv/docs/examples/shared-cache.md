# Share results between two checkouts

Once a laptop has done some work, CI shouldn't have to repeat it. This example plays both parts on one computer: two checkouts with separate local caches, and a small cache server between them.

## Start a cache server

Struo includes a server. With [Struo installed](/guide/getting-started#installation), run these blocks in the same shell. Port 18080 must be free.

```sh
cd "$(mktemp -d)" || exit 1
mkdir laptop ci
echo '{"token": "local-test"}' > token.json
chmod 600 token.json
struo --memory-limit 256MiB cache serve \
  --listen 127.0.0.1:18080 \
  --data-dir "$PWD/store" \
  --token-file token.json > server.log 2>&1 &
server=$!
sleep 2
```

## Create two checkouts

```sh
export BUILD_CACHE_TOKEN=local-test
cat > laptop/struo.star <<'EOF'
infrastructure(
    name = "build_cache",
    kind = "http_cache",
    url = "http://127.0.0.1:18080",
    auth = {"kind": "bearer", "token_env": "BUILD_CACHE_TOKEN"},
)
use_infrastructure(cache = {"provider": "build_cache"})
EOF
printf 'Zoe\nAda\n' > laptop/names.txt
cat > laptop/sort.sh <<'EOF'
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "sorted.txt"
LC_ALL=C sort names.txt > sorted.txt
EOF
cp laptop/* ci/
```

## Do the work once

`XDG_CACHE_HOME` gives each checkout its own local cache, as two computers would have.

```sh
(cd laptop && XDG_CACHE_HOME="$PWD/../laptop-cache" struo exec -- sh sort.sh)
(cd ci && XDG_CACHE_HOME="$PWD/../ci-cache" struo exec -- sh sort.sh && cat sorted.txt)
kill "$server"
```

The first checkout reports a cache miss and sorts the names. The second reports a cache hit and gets `sorted.txt` from the server, although it never ran the script.

A token in plain HTTP is fine for a server on your own computer. Struo refuses to send one to any other address without HTTPS.

## Read next

- [HTTP cache](/guide/infrastructure/http-cache): run this server for a team.
- [CI build cache](/guide/ci): decide which jobs may publish results.
