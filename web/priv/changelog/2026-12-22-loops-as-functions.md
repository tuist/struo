---
title: Write an agent loop as a function
date: 2026-12-22
---

A `loop` target now takes a Starlark function. `for` and `continue` try again,
`if` decides, and calling a step such as `edit`, `test`, or `review` runs it:

```starlark
def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["app/tests"])
        if tests.ok:
            open_pull_request(title = "Fix #%s" % inputs["issue"]["number"])
            return
        feedback = tests
    fail("no attempt passed")

loop(name = "fix-issue", inputs = {"issue": "schemas/issue.json"}, key = "issue.number", run = fix_issue)
```

A loop can now follow what an agent answered, run steps for each task in a plan,
and share functions with other loops. Checks in a row still run at the same
time, and a stopped run still continues where it was. Each `ask_person` call asks
a new question, which `struo loop answer ... no --note "why"` answers with a
reason. New steps include `wait_for_approval`, `permission`, `changed`, and
`comment_on_issue`.

Loops written as a `steps` list keep working, and their runs continue after you
upgrade. Read [Let Agents Change Code Under Your Rules](/docs/guide/loops) for
the new form and how to move a loop over.
