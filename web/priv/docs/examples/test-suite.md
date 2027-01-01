# Run tests in two languages

A change to an API often needs checking in the web app and the service behind it. Put both sets of tests in one suite and you have a single command to run, whichever languages they use.

## Declare the tests

You need [Struo](/guide/getting-started#installation), Node.js 24 or later, and [pytest](https://docs.pytest.org/). Run these blocks in the same shell.

```sh
cd "$(mktemp -d)" || exit 1
cat > total.test.mjs <<'EOF'
import assert from "node:assert";
import test from "node:test";

test("adds prices", () => assert.equal(2 + 3, 5));
EOF
cat > test_total.py <<'EOF'
def test_adds_prices():
    assert 2 + 3 == 5
EOF
cat > struo.star <<'EOF'
node_test(name = "web", entry = "total.test.mjs")
pytest_test(name = "api", srcs = ["test_total.py"])
test_suite(name = "all", tests = ["./web", "./api"])
EOF
struo test all
```

Struo runs them at the same time and reports one pass for `web` and one for `api`.

## Break one of them

```sh
sed 's/== 5/== 6/' test_total.py > broken.py && mv broken.py test_total.py
struo test all
```

The command exits with an error. The output names the test that failed, shows pytest's own message, and gives the path of the full log. The Node.js test still passes.

To run one side on its own, use `struo test web`.

## Read next

- [Run Tests](/guide/graph/testing): pick one case, repeat a flaky test and read reports.
- [Wait for a person](/examples/wait-for-a-person): ask for a decision once the tests pass.
