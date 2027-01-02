# Loops

Checking a change often takes more than one command. You run the tests, fix what failed, run them again, and wait for somebody to approve the result. A loop is that routine written down. Struo follows it, stops when it needs an answer from a person, and later continues from there without repeating the tests.

## Write the routine down

The [graph](/guide/graph) already says how to run your tests. What it can't say is what should happen afterwards. In a loop you say that with a function.

This one is for a library whose tests are a target called `cart_tests`, as in [The language](/guide/language#connect-work-in-a-graph). Use a test target of your own, which `struo query targets` lists, and add the function to your `struo.star`. If you have no project at hand, [this example](/examples/wait-for-a-person) creates one.

```starlark
def release(inputs):
    tests = test(["cart_tests"])
    if not tests.ok:
        fail("the tests do not pass")

    answer = ask_person(
        "confirm",
        question = "Ready to release?",
        sees = [tests],
    )
    if not answer.ok:
        fail("not ready: %s" % answer.note)

loop(name = "release", run = release)
```

`test` and `ask_person` are **steps**. A step does something and returns a result, and `.ok` says whether it went well. What to do about that is up to your function: go on, try again, ask somebody, or give up with `fail`. The last line gives the function a name you can run.

## Run it until it has a question

A loop checks a commit and not the files you have open, so that the person who answers knows exactly which code they are answering for. Add `.struo/` to your `.gitignore`, commit everything, and run the loop:

```sh
struo run release
```

```text
loop release (main) waiting: waiting for an answer to `confirm`: Ready to release?
  latest 8e631fb00a341642528d13546093482d4b70d133  retries 0
  test                     passed  0/1 from cache
```

The command has finished, and nothing keeps running while you decide. You can close the terminal and come back tomorrow. When you know the answer, give it, and run the loop again:

```sh
struo loop answer release confirm yes
struo run release
```

```text
loop release (main) passed: `release` returned
  latest 8e631fb00a341642528d13546093482d4b70d133  retries 0
  test                     passed  0/1 from cache
  confirm                  answered
```

Struo went through your function from the top, but it remembered the test result from the first time, so the only new thing was your answer.

If Struo says that the branch `main` does not exist, your repository has no remote and its main branch has another name. Pass that name to `loop` as `base_branch`.

## See what a new commit changes

An answer counts only for the commit it was given for. To see why that matters, break the library, commit, and run the loop:

```text
loop release (main) failed: the tests do not pass
  latest 4be713d5f8e713a14df9fb823879fd1c7c1e1fc9  retries 0
  test                     failed  0/1 from cache
```

Nobody was asked anything this time, because your function stopped before the question. The command also exits with status 1, so a script that calls it can tell. Now undo the mistake in another commit, and the loop is back at its question:

```text
loop release (main) waiting: waiting for an answer to `confirm`: Ready to release?
  latest 9152975cc00040a7f9ebe453995974c964409765  retries 0
  test                     passed  1/1 from cache
```

`1/1 from cache` means the test didn't run. The code is the same as in the first commit, and Struo already knew that it passes. `0/1` means the test ran. Expect that on a loop's first run, because a loop doesn't use the results of your own `struo test`. A few kinds of test, such as `node_test`, run every time and always say `0/1`.

You can also say no, and add a reason:

```sh
struo loop answer release confirm no --note "Update the changelog first"
struo run release
```

```text
loop release (main) failed: not ready: Update the changelog first
```

Here the note ends the loop. In a loop with an agent, it can become the instructions for the next attempt.

## Choose your steps

Tests and a question are only two of the steps you can use, and a loop needs none of them in particular:

- **Check the code** with `build`, `test` and `lint`, which do what the commands with those names do.
- **Change it in a fixed way** with `edit` and a `command`, such as one that updates your dependencies.
- **Let a coding agent work on it** with `edit`, `review` and `ask_agent`.
- **Get a decision from a person** with `ask_person`, or with `permission` when an agent needs approval before it gets your code.
- **Act outside the repository** with `open_pull_request`, `comment_on_issue` and `merge`.

Since the order is ordinary code, you combine them with `if` and `for`. The [list of steps](/reference/modules/#loops) has the arguments and results of each.

## Read next

- [Agents in Loops](/guide/loops/agents): have an agent fix an issue, with your tests and a person judging its work.
- [Loop Runs](/guide/loops/runs): give a loop an input, and keep several runs going at once.
- [Wait for a person](/examples/wait-for-a-person): copy a small loop and run it in an empty folder.
