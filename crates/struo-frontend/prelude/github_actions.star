# GitHub Actions workflows as graph targets. The files are read as data:
# loading the graph never runs anything a workflow says. `struo run --event`
# replaces each job's target with the steps that the event leads to.

_GITHUB_WORKFLOW_FILES = [".github/workflows/*.yml", ".github/workflows/*.yaml"]

def _github_text(value):
    return value if type(value) == "string" else ""

# Whether some jobs need each other in a circle.
def _github_jobs_circular(needs):
    waiting = dict(needs)
    for _ in range(len(needs)):
        waiting = {name: after for name, after in waiting.items() if any([other in waiting for other in after])}
    return bool(waiting)

# What GitHub would reject the whole file for, as messages.
def _github_workflow_problems(workflow, error):
    if error:
        return ["is not valid YAML: " + str(error)]
    if type(workflow) != "dict":
        return ["must be a mapping with `on` and `jobs`"]
    problems = []
    if not workflow.get("on"):
        problems.append("has no `on`, so nothing starts it")
    jobs = workflow.get("jobs")
    if type(jobs) != "dict" or not jobs:
        return problems + ["has no `jobs`"]
    needs = {}
    for name, job in jobs.items():
        if type(job) != "dict":
            problems.append("job `" + name + "` must be a mapping")
            continue
        if any([char in name for char in ["/", "\\", ":"]]):
            problems.append("job `" + name + "` may only have letters, digits, `-` and `_` in its name")
        needs[name] = _github_values(job.get("needs"))
        if any([type(other) != "string" for other in needs[name]]):
            problems.append("job `" + name + "` must list job names in `needs`")
            continue
        for other in needs[name]:
            if other not in jobs:
                nearest = _nearest_names(other, [candidate for candidate in jobs if candidate != name], limit = 1)
                problems.append("job `" + name + "` needs `" + other + "`, which is not a job of this workflow" + ("; did you mean `" + nearest[0] + "`?" if nearest else ""))
    if not problems and _github_jobs_circular(needs):
        problems.append("has jobs that need each other in a circle")
    return problems

def _github_runner_labels(job):
    runs_on = job.get("runs-on")
    if type(runs_on) == "dict":
        runs_on = runs_on.get("labels")
    return [label for label in _github_values(runs_on) if type(label) == "string"]

def _github_failure(code, message, repairs):
    fail("struo.diagnostic.v1 " + json_encode({"code": code, "message": message, "attribute": "event", "repairs": repairs}))

def _github_workflow_targets(path, text, event, event_problem, images):
    # GitHub names a workflow by its file, as in `gh workflow run web.yml`.
    name = path.split("/")[-1].replace("\\", "-").replace(":", "-")
    decoded = yaml_decode(text, capture_errors = True)
    workflow = decoded["value"]
    problems = _github_workflow_problems(workflow, decoded["error"])
    if problems:
        return [{
            "name": name,
            "kind": "github_workflow",
            "srcs": [path],
            "attrs": {"_optional_resolution": True, "invalid": path + " " + problems[0]},
            # In a run, the file's own result says so, next to the other workflows.
            "diagnostics": [] if event else [{"code": "github_workflow_invalid", "message": path + " " + problem, "repairs": ["Fix " + path + "; GitHub rejects it too"]} for problem in problems],
        }], []
    on = workflow["on"]
    jobs = workflow["jobs"]
    skipped = event_problem or (_github_not_started(workflow, event) if event else None)
    not_started = {"not_started": skipped} if skipped else {}
    targets = [{
        "name": name,
        "kind": "github_workflow",
        "deps": ["./" + name + "." + job for job in jobs],
        "srcs": [path],
        "attrs": {
            "title": _github_text(workflow.get("name")),
            "events": [str(name) for name in (on if type(on) == "dict" else _github_values(on))],
        } | not_started,
    }]
    if event and not skipped:
        github = _github_event_context(event)
        return targets, [_github_job_start(job, name + "." + job, name, path, workflow, github, images) for job in jobs]
    for job_name, job in jobs.items():
        targets.append({
            "name": name + "." + job_name,
            "kind": "github_job",
            "deps": ["./" + name + "." + other for other in _unique(_github_values(job.get("needs")))],
            "srcs": [path],
            "attrs": {
                "title": _github_text(job.get("name")),
                "runs_on": _github_runner_labels(job),
                "uses": _github_text(job.get("uses")),
            } | not_started,
        })
    return targets, []

def _github_workflows_resolver(ctx):
    event = ctx["event"]
    problem = _github_event_problem(event) if event != None else None
    targets = []
    deferred = []
    for path in sorted(ctx["files"]):
        workflow_targets, jobs = _github_workflow_targets(path, ctx["files"][path], event, problem, ctx["attr"].get("images") or {})
        targets.extend(workflow_targets)
        deferred.extend(jobs)
    # With an event, the whole set runs only what the event starts.
    roots = [target["name"] for target in targets if target["kind"] == "github_workflow" and not target["attrs"].get("not_started")]
    return {"targets": targets, "roots": roots, "deferred": deferred, "attrs": {"not_started": problem} if problem else {}}

# The end of a failed step's output, which says what went wrong.
def _github_job_report(job):
    lines = []
    for step in job.get("steps") or []:
        if not step["tolerated"]:
            lines.append("  " + step["step"])
            lines.extend(["    " + line for line in step["tail"].rstrip().split("\n")[-20:]])
    return lines or (["  Struo cannot run this job: " + job["reason"]] if job.get("reason") else [])

def _github_check_started(ctx):
    reason = ctx["attr"].get("not_started")
    if reason:
        _github_failure("github_event_mismatch", ctx["label"]["id"] + " does not run for this event: " + reason, [
            "Pass an event that starts it, such as {\"event\": \"vcs.ref_changed\", \"ref\": \"refs/heads/main\", \"revision\": \"<full commit ID>\", \"repository\": {\"owner\": \"<owner>\", \"name\": \"<name>\", \"default_branch\": \"main\"}}.",
        ])

def _github_job_impl(ctx):
    _github_check_started(ctx)
    encoded = ctx["attr"].get("result")
    if not encoded:
        _github_failure("github_event_missing", ctx["label"]["id"] + " runs for an event, and none was given", ["Run it with `struo run " + ctx["label"]["id"] + " --event event.json`."])
    job = json_decode(encoded)
    if ctx["verb"] == "run" and job["result"] in ["failure", "unsupported"]:
        _github_failure("github_job_failed", "\n".join([ctx["label"]["id"] + ": " + job["result"]] + _github_job_report(job)), ["Fix the step above, or the workflow."])
    if ctx["verb"] == "run" and job["result"] == "skipped" and job["failed"]:
        lines = [ctx["label"]["id"] + " did not run, because a job it needs failed"]
        for failed in job["failed"]:
            lines.extend([failed["job"] + ": failure"] + _github_job_report(failed))
        _github_failure("github_job_failed", "\n".join(lines), ["Fix the job above."])
    result = declare_output("result.json")
    write_path(result, encoded)
    return {"label_id": ctx["label"]["id"], "result": result, "job": job, "artifacts": _github_artifacts(ctx)}

def _github_conclude(label, jobs):
    lines = []
    for target, job in jobs:
        if job["result"] in ["failure", "unsupported"]:
            lines.append(target + ": " + job["result"])
            lines.extend(_github_job_report(job))
    if lines:
        _github_failure("github_workflow_failed", label + " did not pass\n" + "\n".join(lines), ["Fix the jobs above."])
    summary = declare_output("summary.json")
    write_path(summary, json_encode({target: {"result": job["result"], "outputs": job["outputs"]} for target, job in jobs}))
    return summary

def _github_workflow_impl(ctx):
    label = ctx["label"]["id"]
    _github_check_started(ctx)
    jobs = [[dep["label_id"], dep["job"]] for dep in ctx["deps"]]
    if ctx["attr"].get("invalid"):
        jobs = [[label, {"result": "failure", "outputs": {}, "steps": [{"step": "Read the workflow", "tolerated": False, "tail": ctx["attr"]["invalid"]}]}]]
    # Run directly, a workflow fails with its jobs. For the whole set of
    # workflows, that target reports all of them together.
    provider = {"label_id": label, "jobs": jobs}
    if ctx["verb"] == "run":
        provider["summary"] = _github_conclude(label, jobs)
    return provider

def _github_workflows_impl(ctx):
    _github_check_started(ctx)
    summary = _github_conclude(ctx["label"]["id"], [job for dep in ctx["deps"] for job in dep["jobs"]])
    return {"label_id": ctx["label"]["id"], "summary": summary}

github_workflows = target_kind(
    docs = "The GitHub Actions workflows of a repository. Struo reads `.github/workflows` and adds one target per workflow and one per job. `struo run github_actions --event event.json` runs every workflow that the event starts. Plain `struo build` and `struo test` never start them.",
    attrs = [
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative globs of the workflow files to read. Defaults to srcs when empty.", configurable = False),
        attr("images", "map<string, string>", default = "{}", docs = "The container image that a job's machine starts from, by the label in the job's `runs-on`. Use it for a label Struo does not know, or for an image with more tools.", configurable = False),
        attr("not_started", "string", docs = "Why the event given to `struo run` cannot be used.", configurable = False),
    ],
    resolver = _github_workflows_resolver,
    deps = [dep("deps", ["jobs"], "The workflows found in the repository.")],
    providers = ["summary"],
    verbs = [verb("run", ["default"])],
    impl = _github_workflows_impl,
    examples = [example(
        "github-actions-workflows",
        name = "GitHub Actions workflows",
        use_when = "Use this when a repository has GitHub Actions workflows and their jobs should appear in the graph. Discovery adds it by itself; nothing has to be declared.",
    )],
)

github_workflow = target_kind(
    docs = "One GitHub Actions workflow, named after its file, such as `web.yml`. It depends on its jobs. `struo run web.yml --event event.json` runs it for one event.",
    attrs = [
        attr("title", "string", default = "\"\"", docs = "The workflow's own `name`.", configurable = False),
        attr("events", "list<string>", default = "[]", docs = "The GitHub events in the workflow's `on`, such as `push`.", configurable = False),
        attr("invalid", "string", docs = "Why GitHub would reject the file.", configurable = False),
        attr("not_started", "string", docs = "Why the event given to `struo run` does not start the workflow.", configurable = False),
        attr("_optional_resolution", "bool", default = "false", docs = "Set on a workflow file GitHub would reject, so that it does not stop queries about the rest of the graph. `struo query validate-workspace` still reports it.", configurable = False),
    ],
    deps = [dep("deps", ["job"], "The jobs of the workflow.")],
    providers = ["jobs", "summary"],
    verbs = [verb("run", ["default"])],
    impl = _github_workflow_impl,
    examples = [example(
        "github-workflow",
        name = "One workflow",
        use_when = "Use this to see which jobs a workflow file holds and which events start it.",
        path = "examples/github-actions-workflows",
    )],
)

github_job = target_kind(
    docs = "One job of a GitHub Actions workflow, named after the file and the job, such as `web.yml.check`. It depends on the jobs in its `needs`. `struo run web.yml.check --event event.json` runs it after the jobs it needs.",
    attrs = [
        attr("title", "string", default = "\"\"", docs = "The job's own `name`, before expressions in it are evaluated.", configurable = False),
        attr("runs_on", "list<string>", default = "[]", docs = "The runner labels in `runs-on`, before expressions in them are evaluated.", configurable = False),
        attr("uses", "string", default = "\"\"", docs = "The reusable workflow the job calls instead of running steps.", configurable = False),
        attr("not_started", "string", docs = "Why the event given to `struo run` does not start the job's workflow.", configurable = False),
        attr("result", "string", docs = "How the job ended for the event given to `struo run`, as JSON.", configurable = False),
    ],
    deps = [dep("deps", [], "The jobs that must finish first. After a run, what the job did.")],
    providers = ["result", "job", "artifacts"],
    verbs = [verb("run", ["default"])],
    impl = _github_job_impl,
    examples = [example(
        "github-job",
        name = "One job",
        use_when = "Use this to see what a job waits for and which runner it asks for.",
        path = "examples/github-actions-workflows",
    )],
)

# Both spellings of the extension find the same seed, which reads all files.
# GitHub looks only at the root of a repository.
def _github_native_project(marker):
    return native_project(
        target_kind = "github_workflows",
        docs = "Recognizes GitHub Actions workflows from " + marker + " and emits a target for each workflow and each job.",
        markers = [marker],
        target_name = "github_actions",
        inputs = _GITHUB_WORKFLOW_FILES,
        manifests = _GITHUB_WORKFLOW_FILES,
        exclude = _native_project_generated_dirs(),
        on_match = "stop",
        max_depth = 1,
    )

github_actions = _github_native_project(".github/workflows/*.yml")

github_actions_yaml = _github_native_project(".github/workflows/*.yaml")
