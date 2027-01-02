# Run tests when a branch changes

CI services each have their own way to say "run this when `main` changes". A [trigger](/guide/infrastructure/triggers) writes that rule in `struo.star`, so you can try it on your computer before any CI service is involved. Triggers are experimental.

## Declare the trigger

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
case "$(uname -s)" in Darwin) os=macos ;; *) os=linux ;; esac
case "$(uname -m)" in arm64|aarch64) arch=arm64 ;; *) arch=x86_64 ;; esac
cat > struo.star <<EOF
node_test(name = "tests", entry = "total.test.mjs")

trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
    invoke = [{
        "target": "tests",
        "verb": "test",
        "configuration": {"os": "$os", "arch": "$arch", "tokens": []},
    }],
)
EOF
git add .
git -c user.name=Ada -c user.email=ada@example.com commit -m "Add a trigger"
struo edit activate-triggers --revision "$(git rev-parse HEAD)"
```

The last command approves the trigger as it is in this commit. Later edits don't take effect until you approve them too, so a pull request can't switch off its own tests.

## Send it an event

```sh
event="$(mktemp)"
cat > "$event" <<EOF
{"event": "vcs.ref_changed", "ref": "refs/heads/main", "revision": "$(git rev-parse HEAD)"}
EOF
struo run --trigger verify-main --event "$event"
```

Struo runs the test and prints a JSON record with `"status": "passed"`.

## Try another branch

```sh
sed 's/main/topic/' "$event" > "$event.topic"
struo query trigger-plan verify-main --file "$event.topic"
```

This one fails, because the trigger only listens to `main`. The message lists the events and branches it accepts.

## Read next

- [Triggers](/guide/infrastructure/triggers): schedules, pull requests and affected tests.
- [Triggers in CI](/guide/infrastructure/triggers/ci#github-actions): send real events from a workflow.
