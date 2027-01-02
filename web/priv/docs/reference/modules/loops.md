# Loop helpers

These helpers are the steps of a [loop](/guide/loops): an agent edits the code, tests run, a
person answers a question. Every `struo.star`, and every file it loads, can call them to write a
[`loop`](/reference/prelude/loop) target.

A loop is either a function or a list of steps. Inside the function that
`loop(run = ...)` names, a step runs and returns its result. In a `steps` list,
it returns a plain value the loop's attributes hold, so a typo in a helper's
arguments fails when the file loads, and a wrong step reference fails when the
loop is analyzed. A file may define its own function with one of these names; its
definition wins in that file.

## Results

What a step returns inside a loop function has three fields:

- `.ok`: a verb step passed, a review has no findings of severity `error` or
  `warning`, a person said yes or approved, or an `edit` changed the code to
  something the run did not have yet.
- `.output`: the data of an `ask_agent`, the findings of a `review`, or the
  targets and failures of a verb step.
- `.note`: what a person wrote with an answer to `ask_person`.

`build`, `test`, `lint`, `verb`, and `review` start at once, and the function
goes on; reading a field waits for them, so checks in a row run together. Every
other step waits for the checks before it. A step that cannot run, for example
because a credential is missing, stops the run for a person to look at and never
reaches the function.

`feedback` takes a result or a list of results and hands the step the reasons of
those that are not ok. `sees` takes a list of results and hands the step what they
returned. `advisory = True` lets the function act without reading a check's
result.

## Steps

- `edit(name, agent = None, command = None, candidates = 1, when = None, sees = [], feedback = None)`:
  an agent, or a fixed command such as `["cargo", "update"]`, changes the code,
  and Struo commits the result. Set exactly one of `agent` and `command`.
  `candidates` starts that many attempts in parallel.
- `review(name, agent, target = None, reuse = "run", when = None, sees = [], advisory = False)`:
  an agent returns findings about the latest commit, for `target` or the whole
  workspace. `reuse = "across_runs"` lets a later run reuse the result.
- `ask_agent(name, agent, output, reuse = "run", when = None, sees = [], feedback = None)`:
  an agent returns data matching the package-relative JSON Schema `output`. It
  cannot change code.
- `ask_person(name, question, output = None, when = None, sees = [])`: asks a
  person and waits for the answer. In a function the answer is yes or no with an
  optional note, and each call is a new question. In a `steps` list the answer is
  any JSON, structured when `output` names a schema.
- `build(targets = [], affected = False, rerun = False, name = "build", when = None, advisory = False)`,
  `test(...)`, and `lint(...)` take the same arguments, with `name` defaulting
  to `test` and `lint`. They apply the verb to the targets at the latest
  commit. `affected = True` selects the targets the change can reach, and
  `rerun = True` ignores earlier results. A target is a workspace path such as
  `"services/payments"`; in a `steps` list, `input("name")` takes it from the
  loop's inputs.
- `verb(verb, targets = [], name = None, affected = False, rerun = False, when = None, advisory = False)`
  applies any other verb; `name` defaults to the verb.
- `action(name, effect, without_approval = False, when = None, sees = [])`:
  changes something outside the repository. Forge modules such as
  `open_pull_request` build actions.

These work only inside a loop function:

- `changed(*globs)`: whether the change since the run's base touches matching
  paths.
- `permission(name, by, agents)`: waits until a person with the role `by` lets
  the run use `agents`. Each call asks once. On a server, only a person on the
  server can grant; on this machine, `struo loop grant` does at an interactive
  terminal.
- `wait_for(name, observe, approval = False)`: waits until the command `observe`
  reports that a state holds, which is ok, or fails, which is not. It prints
  `{"state": "holds"}`, `"fails"`, or `"pending"`, with the commit it describes as
  `"revision"`; the other fields it prints reach the step that gets the result as
  `feedback`. `approval = True` counts it as an approval, which an action that
  merges needs.

A name that ends in `:` and a number is refused, because Struo names a step's
later calls that way, such as `confirm:2`.

## Conditions in a `steps` list

- `require(*conditions, else_back_to = None, name = None)`: the run continues
  when every condition holds. When one fails, the run goes back to the earlier
  `edit` or `ask_agent` that `else_back_to` names, or fails without it. An
  unnamed `require` is named `require`, then `require_2`, and so on.

`when` takes a condition, a list of conditions that must all hold, or
`any_of(...)`; the step runs only when it holds. `sees` names earlier steps
whose outputs reach the step as data. Inside a function, these helpers fail and
name what to write instead.

- `passed(step)` and `failed(step)`: a verb step succeeded, or failed, at the
  latest commit.
- `clear(step, blocking = ["error", "warning"])`: a `review`, `ask_agent`, or
  `ask_person` step has no findings at those severities.
- `touches(*globs)`: the change since the run's base touches matching paths.
- `answered(step)`: a person answered the `ask_person` step.
- `any_of(*conditions)`: at least one condition holds.
- `observed(name, observe, approval = False)`: a command reports the state, as
  forge modules do. `observe` prints `{"state": "holds"}`, `"fails"`, or
  `"pending"`, with the commit it describes as `"revision"`. `approval = True`
  counts it as an approval, which an action that merges needs.
- `granted(name, by, for_run = False)`: a person with the role `by` allowed
  what the steps after this `require` can do, up to the next `require`. Use it
  only directly in a `require`; each grant needs its own `name`. A grant covers
  the commit those steps start from and the commits they make, so a send-back
  into them asks again, unless `for_run = True` keeps one grant for the whole
  run. On a server, only a person on the server can grant; on this machine,
  `struo loop grant` does at an interactive terminal.

## Effects and commands

- `effect(observe, apply, merges = False, push = False, protected_paths = [])`:
  `observe` prints `{"done": true}` when the destination is already in the
  intended state, and `apply` brings it there. `push = True` pushes the run's
  branch before `observe`. An effect with `merges = True` always needs an
  observed approval. `protected_paths` lists globs the destination treats as
  configuration, such as CI workflows; a loop holding the effect fails any
  agent's commit that touches them.
- `command(argv, secrets = {}, timeout_seconds = 120, literals = {})`: a command that runs on
  the machine running the loop, outside any sandbox. `secrets` maps an
  environment variable to a `secret(...)`. Arguments may use `{revision}`,
  `{branch}`, `{base}`, `{run_id}`, `{call_id}` (an id that stays the same when a
  run repeats a call), `{summary}` (a Markdown file), `{input:<dot path>}`,
  `{output:<step>}` (a JSON file), and `{literal:<name>}`, the text `literals`
  holds under that name. Pass text an agent or a person wrote through `literals`,
  so nothing inside it is replaced.

## Agents

- `agent(harness, program, args, prompt, env = {}, model = None, pins_model = True, upstreams = [], allow = [], read_only = [], home_files = [], timeout_seconds = 3600, memory_mb = 2048)`
  describes an agent CLI for a harness module. `args` and `env` may use
  `{prompt}` (the prompt text), `{request}` (a JSON file with the task data),
  `{output}` (the file the agent writes its JSON result to), `{output_schema}`,
  `{model}`, and `{upstream:<name>}` (the proxy URL for an upstream).
  `read_only` lists host paths the agent sees, and may use `{which:<program>}`
  for the program's path on `PATH` and `{which_root:<program>}` for its install
  prefix, two directories up. `home_files` lists files under the user's home
  that the sandbox's private home gets a copy of.
- `upstream(name, url, header, value, secret, methods, path_prefixes)`: a
  service the step proxy forwards to, adding `header` with `value`, in which
  `{secret}` stands for the secret's value. The agent never sees the value.
- `amp(prompt, model = None, timeout_seconds = 3600)` runs the Amp CLI in
  execute mode against `https://ampcode.com` through the proxy. Its `amp`
  secret comes from the user configuration, then `AMP_API_KEY`. Amp picks its
  own model, so `model` is only recorded.
- `claude(prompt, model = None, timeout_seconds = 3600)` runs Claude Code in
  print mode against `https://api.anthropic.com` through the proxy, passing
  `--model` when `model` is set. Its `anthropic` secret comes from the user
  configuration, then `ANTHROPIC_API_KEY`.

`prompt` is a package-relative Markdown file.

## GitHub

These helpers run the `gh` CLI with the `forge-write` secret as `GH_TOKEN`,
taken from the user configuration, then `GH_TOKEN`, then `gh auth token`.

- `open_pull_request(title, name = "open_pull_request", when = None, sees = [])`
  pushes the run's branch and opens a pull request into the base branch with
  the run's summary as its body, unless one is already open. In a `steps`
  list, `title` may use the command placeholders, such as
  `"Fix #{input:issue.number}"`.
- `comment_on_issue(body, issue = None, name = "comment_on_issue", when = None)`
  comments on an issue, by default the one whose number is the input
  `issue.number`. Continuing a run never posts the same comment twice.
- `wait_for_approval(name = "approval")`, inside a function, waits until a
  person approves the pull request's current head commit, which is ok, or
  requests changes on it, which is not. As `feedback` it hands over the text of
  those reviews, but not comments on single lines.
- `merge(name = "merge", when = None)` squash-merges the pull request only when
  its head is still the verified commit.
- `approved()`, in a `steps` list, holds when the pull request's review decision is approved and
  a reviewer approved its current head commit, fails when a reviewer's latest
  review requests changes on that commit, and is pending otherwise, including
  when the only approval is of an earlier commit. It counts as an approval.
- `no_requested_changes()`, in a `steps` list, fails when a reviewer's latest review requests
  changes on the current head commit and holds otherwise.
- Opening and merging a pull request protect `.github/**`, so a commit made for an agent can never
  change the workflows that run when the branch is pushed.

## Secrets

`secret`, `secret_from_env`, `secret_from_command`, `secret_from_file`,
`secret_from_user_config`, and `secret_from_provider` take the same arguments
as in [Secrets](/reference/modules/secrets), and declare the secrets that `command(secrets = ...)`
and `upstream(secret = ...)` use.
