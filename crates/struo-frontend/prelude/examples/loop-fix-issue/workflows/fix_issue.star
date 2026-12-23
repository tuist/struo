writer = amp(prompt = "prompts/write.md")
reviewer = claude(prompt = "prompts/review.md")

def fix_issue(inputs):
    feedback = None
    for attempt in range(4):
        edit("write", agent = writer, feedback = feedback)
        tests = test(["app/tests"])
        findings = review("review", agent = reviewer, target = "app/tests")
        if not (tests.ok and findings.ok):
            feedback = [tests, findings]
            continue

        open_pull_request(title = "Fix #%s" % inputs["issue"]["number"])
        decision = wait_for_approval()
        if decision.ok:
            return merge()
        feedback = decision
    fail("no attempt was accepted")

def fix_issue_loop():
    loop(
        name = "fix-issue",
        inputs = {"issue": "schemas/issue.json"},
        key = "issue.number",
        run = fix_issue,
    )
