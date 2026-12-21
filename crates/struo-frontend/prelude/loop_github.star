# GitHub forge for `loop` steps, available in every struo.star. Every
# command runs the `gh` CLI on the machine running the loop and shapes its
# output with `--jq` into the generic contract: an effect's `observe` prints
# {"done": bool}, and an observed condition prints {"state": "holds",
# "fails", or "pending", "revision": the pull request head}.

# Workflows run with the repository's secrets as soon as a branch is pushed,
# so no commit made for an agent may change them.
_GITHUB_PROTECTED = [".github/**"]

def _github_forge_write():
    return secret("forge-write", sources = [
        secret_from_user_config(),
        secret_from_env("GH_TOKEN"),
        secret_from_command(["gh", "auth", "token"]),
    ])

def _github(argv):
    return command(["gh"] + argv, secrets = {"GH_TOKEN": _github_forge_write()})

# Each reviewer's latest submitted review, and the pull request head. A review
# counts only for the commit it was given on. GitHub's decision may still
# rest on an approval of an earlier head, so an approval holds only when every
# reviewer's standing approval is of the current head: then the decision can
# rest on nothing else.
_GITHUB_LATEST_REVIEWS = '.headRefOid as $head | ([.reviews[] | select(.state == "APPROVED" or .state == "CHANGES_REQUESTED" or .state == "DISMISSED")] | group_by(.author.login) | map(max_by(.submittedAt))) as $latest | ($latest | any(.state == "CHANGES_REQUESTED" and .commit.oid == $head)) as $changes | ($latest | map(select(.state == "APPROVED"))) as $approvals | ($approvals | length > 0 and all(.commit.oid == $head)) as $approved | ($latest | any(.state == "CHANGES_REQUESTED")) as $stale_changes | '

def _github_review_state(jq):
    return _github(["pr", "view", "{branch}", "--json", "reviewDecision,reviews,headRefOid", "--jq", _GITHUB_LATEST_REVIEWS + jq])

def open_pull_request(title, name = "open_pull_request", when = None, sees = []):
    return action(
        name = name,
        effect = effect(
            observe = _github(["pr", "list", "--head", "{branch}", "--state", "open", "--json", "number", "--jq", "{\"done\": (length > 0)}"]),
            apply = _github(["pr", "create", "--head", "{branch}", "--base", "{base}", "--title", title, "--body-file", "{summary}"]),
            push = True,
            protected_paths = _GITHUB_PROTECTED,
        ),
        # Opening a change request is how a person gets to approve it.
        without_approval = True,
        when = when,
        sees = sees,
    )

def merge(name = "merge", when = None):
    return action(
        name = name,
        effect = effect(
            observe = _github(["pr", "view", "{branch}", "--json", "state", "--jq", "{\"done\": (.state == \"MERGED\")}"]),
            apply = _github(["pr", "merge", "{branch}", "--squash", "--match-head-commit", "{revision}"]),
            merges = True,
            protected_paths = _GITHUB_PROTECTED,
        ),
        when = when,
    )

def approved():
    return observed(
        name = "approved",
        # GitHub's own decision says whose approval counts; the latest
        # reviews say which commit it was given on.
        observe = _github_review_state('{"state": (if $changes then "fails" elif .reviewDecision == "APPROVED" and $approved then "holds" else "pending" end), "revision": $head}'),
        approval = True,
    )

def no_requested_changes():
    return observed(
        name = "no_requested_changes",
        observe = _github_review_state('{"state": (if $changes then "fails" elif $stale_changes then "pending" else "holds" end), "revision": $head}'),
    )
