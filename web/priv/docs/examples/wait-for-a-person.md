# Wait for a person

Some work can go on by itself until somebody has to decide. A [loop](/guide/loops) can run the tests, stop at a question, and pick up from there when the answer arrives, even if you closed the terminal in between.

## Write the loop

You need [Struo](/guide/getting-started#installation), Git, and Node.js 24 or later. Run these blocks in the same shell.

```sh
cd "$(mktemp -d)" || exit 1
git init -b main
echo .struo/ > .gitignore
cat > total.test.mjs <<'EOF'
import assert from "node:assert";
import test from "node:test";

test("adds prices", () => assert.equal(2 + 3, 5));
EOF
cat > struo.star <<'EOF'
node_test(name = "tests", entry = "total.test.mjs")

def release(inputs):
    tests = test(["tests"])
    if not tests.ok:
        fail("the tests do not pass")
    answer = ask_person("confirm", question = "Ready to release?", sees = [tests])
    if not answer.ok:
        fail("not ready: %s" % answer.note)

loop(name = "release", run = release)
EOF
git add .
git -c user.name=Ada -c user.email=ada@example.com commit -m "Add a release loop"
```

A loop runs committed code, which is why the example makes a commit.

## Run it up to the question

```sh
struo run release
```

The test passes and the loop reports that it is `waiting` for an answer to `confirm`. The command has finished, so nothing keeps running in the background.

## Answer and continue

```sh
struo loop answer release confirm yes
struo run release
```

The loop now reports `passed`. It kept the test result from before the question instead of running the test again. Answer `no --note "Fix the changelog first"` on a new commit and the loop fails with your note.

## Read next

- [Agents in loops](/guide/loops/agents): let an agent try until the tests pass.
- [Run tests when a branch changes](/examples/branch-trigger): start work from an event.
