load("workflows/fix_issue.star", "fix_issue_loop")

def app():
    node_test(
        name = "tests",
        entry = "greeting.test.mjs",
    )

directory("app", app)

directory("workflows", fix_issue_loop)
