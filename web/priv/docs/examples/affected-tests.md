# Preview affected tests

Check how [test selection](/guide/graph/test-selection) handles a shared file before you use it in CI. You'll ask Struo for two test plans without running any tests.

## Declare two test targets

With [Struo installed](/guide/getting-started#installation), run these blocks in the same shell. Empty files are enough to inspect dependencies. You don't need Node.js for this preview.

```sh
cd "$(mktemp -d)" || exit 1
touch cart.test.mjs tax.test.mjs cart.mjs tax.mjs shared.mjs
cat > struo.star <<'EOF'
node_test(name = "cart", entry = "cart.test.mjs", srcs = ["cart.mjs", "shared.mjs"])
node_test(name = "tax", entry = "tax.test.mjs", srcs = ["tax.mjs", "shared.mjs"])
EOF
```

Each [node_test](/reference/prelude/node_test) lists its own source file and the shared file in `srcs`.

## Compare the plans

```sh
struo query test-plan --changed-path cart.mjs
struo query test-plan --changed-path shared.mjs
```

The first plan should list only `cart`. The second should list both `cart` and `tax`, in either order. If a target is missing, check its `srcs` before relying on the plan.

The [test plan](/reference/cli/query/test-plan) shows what Struo would run. It doesn't tell you whether the tests pass or whether you declared every file they read.
