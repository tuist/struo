# Loop Runs

Every time a [loop](/guide/loops) starts on something new, Struo opens a run. The run remembers what each step returned, so the loop can stop for a day and continue where it was. This page is about telling runs apart: which one a command continues, when a new one starts, and how to have several at once.

## One run for each commit

Without any settings, a run belongs to your branch and its latest commit. Run the loop again on the same commit and it continues, or shows you the result again if it has already passed or failed. Make a commit, and the next command starts over with new checks and new questions.

That suits a loop that judges work you commit yourself, because fixing a failure means making another commit.

## One run for each thing you work on

Sometimes the commit isn't what matters. If you prepare version 2.1 while 2.2 is waiting for an answer, you want a run for each. Give the loop an input, and make it the `key`:

```starlark
def release(inputs):
    tests = test(["cart_tests"])
    if not tests.ok:
        fail("the tests do not pass")

    answer = ask_person(
        "confirm",
        question = "Ready to release %s?" % inputs["version"],
        sees = [tests],
    )
    if not answer.ok:
        fail("not ready: %s" % answer.note)

loop(
    name = "release",
    inputs = {"version": "schemas/version.json"},
    key = "version",
    run = release,
)
```

`schemas/version.json` is a [JSON Schema](https://json-schema.org/) that describes the version to whoever reads the loop. Struo doesn't check the value against it:

```json
{ "type": "string" }
```

Commit both files and start two runs:

```sh
struo run release --input version=2.1
struo run release --input version=2.2
```

```text
loop release (2.1) waiting: waiting for an answer to `confirm`: Ready to release 2.1?
  latest 476d74a11889618bc6b4093fb3d55e0c0f127123  retries 0
  test                     passed  0/1 from cache

loop release (2.2) waiting: waiting for an answer to `confirm`: Ready to release 2.2?
  latest 476d74a11889618bc6b4093fb3d55e0c0f127123  retries 0
  test                     passed  1/1 from cache
```

The name in parentheses is the key. Use the same input in every command that is about that run, including the answer:

```sh
struo loop answer release confirm yes --input version=2.1
struo run release --input version=2.1
```

The command that Struo prints while it waits leaves out `--input`, so add it yourself.

### What a key changes

A run with a key stays at the commit it started from. You can keep committing while version 2.2 waits, and the answer will still be about the code that was tested.

It also means that a run that failed stays failed. Fixing the code and repeating the command shows you the same failure, because that run is about the old commit. Start a run with another key, such as `version=2.2.1`, to check the new code. The old run does nothing more, so you can leave it. If you expect to fix failures by hand, leave `key` out.

Loops in which [an agent makes the changes](/guide/loops/agents) don't have this problem. Their commits belong to the run, so a key such as the issue number works well.

Editing the loop itself starts every run again, with or without a key, because the old results came from other rules.

## Pass larger inputs

A value can be text, a number or JSON. For anything long, put the JSON in a file and give its path after `@`:

```sh
struo run fix-issue --input issue=@issue.json
```

A `key` can name one field of the input, such as `issue.number`. To answer a question, you then need only that field:

```sh
struo loop answer fix-issue confirm yes --input issue='{"number": 12}'
```

## See what is waiting

```sh
struo query loop-runs
```

This lists the latest runs, with the status of each, the reason it stopped and the question it is waiting on. Add `--loop release` to see those of one loop. The records are in `.struo/` on your computer, so deleting that directory deletes them.

To see which loops a repository has and which inputs they take, run `struo query workflows`:

```text
release  loop  inputs: version
```

## Read next

- [Agents in Loops](/guide/loops/agents): start a run for an issue and let an agent work on it.
- [What Ran](/guide/memory/evidence): look at the record of everything else Struo ran.
- [`struo loop`](/reference/cli/loop): look up the commands that act on a run.
