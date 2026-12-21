loop(
    name = "fix-issue",
    inputs = {"issue": "schemas/issue.json"},
    key = "issue.number",
    max_retries = 3,
    steps = [
        edit("write", agent = amp(prompt = "prompts/write.md")),
        test(["app/tests"]),
        review("review", agent = claude(prompt = "prompts/review.md"), target = "app/tests"),
        require(passed("test"), clear("review"), else_back_to = "write"),
        open_pull_request(title = "Fix #{input:issue.number}"),
        require(approved(), no_requested_changes(), else_back_to = "write"),
        merge(),
    ],
)
