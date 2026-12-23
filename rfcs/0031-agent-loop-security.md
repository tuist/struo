# Agent loop security

Status: draft

In an agent loop, Struo should treat every agent, and all code an agent writes, as untrusted. Every credential stays on the machine running the loop, and agents and their code get only what a step declares. [RFC 0028](0028-agent-loops.md) introduced the pieces: a filesystem sandbox for agent steps, a credential proxy, an egress allowlist, a run-scoped cache, protected paths, approvals with provenance, and a secret scanner before effects. This RFC sets the trust boundary those pieces enforce, closes the gaps between them, and adds what they lacked: declared secrets with sources and audit, a rule for untrusted text, and the conditions remote workers and agent sessions must meet ([RFC 0030](0030-writing-loops.md)).

[swamp](https://swamp-club.com/manual) is the reference. Its security mostly concerns secrets and authority, and Struo adopts most of that. Swamp's manual describes extensions as arbitrary code running on the user's machine with the user's environment, and it documents no sandbox for them. Struo runs code that nobody has reviewed, so isolating it is the core of this design. This RFC replaces RFC 0028's "Vaults: none" and its rule that the proxy reads a credential from the environment by logical name; the environment becomes one source among several.

## The story

The security page of the loops guide should open with this:

> **Your agents never hold a credential, and the code they write never gets one.**
>
> An agent step gets a copy of your code and the toolchains it builds with, and nothing else from your machine: no home directory, no Git history, no environment variables, none of your own configuration files. It reaches its model through Struo, which adds the key on the way out, so the key never enters the agent's process. Apart from your model provider, it reaches only the hosts the loop lists. When Struo builds and tests a commit an agent wrote, that code runs under the same rules. A step that needs a secret names it in the loop file. Struo reads the secret from your secret manager when the step needs it, keeps it out of every log and record, and refuses to publish anything that contains it. Opening a pull request and merging use credentials no agent can reach, so an agent cannot approve or merge its own work.

## What swamp does and what Struo takes

| Swamp | What it guarantees | Struo |
| --- | --- | --- |
| Vaults referenced by name with `vault.get()`, resolved when a step runs | Secrets never land in definitions, run data, or caches | Secrets are declared by name and resolved when a consumer needs them (Secrets) |
| Swappable vault providers: local encryption, 1Password, AWS Secrets Manager, extension providers | Solo use without infrastructure; teams use their secret manager | Secret sources are Starlark modules over three generic sources that read the environment, run a command, or read a file. Struo keeps no encrypted store of its own (Why Struo has no vault) |
| A workflow's `vaults:` list, held at resume to both the recorded and the current list | A workflow's own reads are limited to the vaults it names; a nested `swamp` command is not | The secrets a loop references, recorded when the run starts. A new definition revision already fences the run, and no sandboxed process can reach a secret source |
| Values mounted as `__SWAMP_VAULT_N` variables in shell steps, though a step sent to a remote worker gets resolved arguments | Secrets stay out of the local command line and logs | Starlark sees only handles. Three primitives dereference them, none of them argv, and remote machines never get them |
| Redaction as `***`, except sensitive field values under three characters | Secrets don't show up in output | Redaction, plus an encoded-value scan before anything leaves the loop host |
| Workflow inputs are inert; a secret passed as an input persists in cleartext | Untrusted text is never evaluated | Inputs are JSON data, never evaluated, and can't carry secrets. Agent output can't choose destinations (Untrusted content) |
| The orchestrator holds every credential, and workers proxy reads through it | A worker holds nothing while idle | The loop host holds every credential. Swamp ships each step's resolved secrets, and by default an environment snapshot limited by `dispatch-env-allow`, to workers. Struo sends workers and session machines no secret values at all |
| `approve` is a separate action, though `run` implies it by default | Separation of duties is possible | Excluding the run's starter is likewise an option. Struo adds a rule for identities on the forge: no identity an agent's work runs through can approve |
| Automatic dependency resolution only from trusted collectives; bundles checked against the publisher's audited digest | Installing doesn't silently widen what runs | Modules that hold authority are pinned by digest in the definition revision and loaded only from trusted sources. A loop's authority report lists everything they can do |
| Command audit timeline and vault audit trail | You can tell what ran and who read which secret | A run audit of secret resolutions, proxied requests, effects, and refusals. Reads are always recorded |
| No process sandbox | | Agent and candidate sandboxes (Zones) |

## Threat model

Struo defends against four actors:

- **The agent**, steered by text it reads: issue bodies, review comments, repository files, dependency documentation, and pages it fetches. Any agent step can be steered, including one that only reviews, because the repository itself may contain injected instructions.
- **Code the agent wrote**, when Struo loads its graph, builds it, or tests it.
- **Someone who pushes to the work branch during a run**, whose head the run may adopt (RFC 0028).
- **A remote worker or session machine** that is compromised or curious.

What they could take or damage: model, forge, cloud, and cache-write credentials; the shared cache; the repository and its branches; run state, evidence, and approvals; the confidentiality of the source code; the host machine; and the budget for tokens and compute.

Out of scope, and stated in the docs:

- Processes running as the same OS user, which can do whatever that user can, including local approvals (RFC 0028).
- The model provider seeing what the agent sends it, and tools the provider runs on its own servers.
- Merges made directly on the forge.
- Whether tests changed by the agent still test anything, which only review can judge.
- Loop authors. A definition revision is trusted the way CI configuration is.

## Zones

| Zone | What runs there | Credentials | Reaches |
| --- | --- | --- | --- |
| Loop host | Struo, run state, secret sources, the credential proxy, `require`, effects | All of the run's secrets, resolved when needed | Everything the user can |
| Agent sandbox | One agent step's harness, and whatever the harness runs | None. Requests to an upstream carry a placeholder that the proxy replaces, and registry upstreams add read credentials in the proxy | A private worktree, read-only declared inputs, read-only system and toolchain paths, generated harness configuration, a private home and temporary directory, and the proxy |
| Candidate sandbox | Everything at a candidate: graph loading, actions, Struo's own file actions, and `edit(command = ...)` commands | None. Registry upstreams add read credentials in the proxy | Its inputs, read-only system and toolchain paths, a private scratch directory, a private home and temporary directory, and the proxy when its actions need the network |

A **candidate** is any commit an agent or command step produced or the run adopted (RFC 0028). The commit a run starts at is a candidate too when its branch is under the loop's work-branch prefix and the commit isn't reachable from `base_branch`, or when the range from the merge base contains a commit that run state records as authored or adopted by Struo, or one carrying Struo's authoring trailer. The prefix rule doesn't depend on run state, which CI loses between jobs, or on trailers, which adopted pushes don't carry. So a run restarted after a fence never treats an agent's commit as a person's. On a branch-keyed run, the work branch is the developer's own, so a commit someone else pushed there gets the trust ordinary CI gives it.

Only data crosses from a sandbox to the loop host, and Struo checks all of it:
- An output tree becomes a commit (RFC 0028).
- Structured output is validated against its schema before it becomes evidence.
- The action list from a candidate's graph load is checked against the candidate rules below before anything runs.
- Declared outputs are copied into the run store without following symbolic links.

No sandbox mounts the run store, the shared cache, `.struo/`, or `.git`.

### Filesystem

Struo's read-only sandbox (bubblewrap, Landlock, and seccomp on Linux; Seatbelt on macOS) mounts all of `/` read-only and denies every socket. Neither suits agents: an agent needs a socket for the proxy, and with all of `/` visible, it could read `~/.ssh`, a CI runner's other checkouts, or a `.git/config` holding the forge token `actions/checkout` persisted. So the agent and candidate sandboxes reuse those mechanisms with a new profile, built from an allowlist:

- **Linux:** the sandbox starts from an empty root. It mounts the system paths read-only, then the declared toolchain subpaths, the worktree or inputs, and the proxy's socket. A path that isn't mounted doesn't exist inside, so no Unix socket outside the view can be reached, and the sandbox's own network namespace isolates abstract sockets.
- **macOS:** Seatbelt denies file reads by default and allows the same paths. It denies outbound connections to Unix sockets and Mach services except a fixed baseline the docs list, such as the certificate trust service TLS clients need. The keychain services (`com.apple.SecurityServer`, `com.apple.securityd*`, and `com.apple.secd`) are never allowed, so `git credential-osxkeychain` and similar helpers fail inside the sandbox.

Paths are mounted from shallowest to deepest, so a nested path takes its own mode: a writable output directory inside read-only sources stays writable, and a protected path inside the worktree stays read-only. A protected path must be a direct child of its writable root, such as `.claude/` rather than `.claude/settings.json`. Otherwise an agent could rename the directory between them and put its own file in its place. `.git` and `.struo` are hidden in every visible root, read-only ones included. On Linux, the seccomp filter allows only Unix, IP, and routing netlink sockets, because `AF_VSOCK` crosses the network namespace to a VM host. It also denies the kernel keyring calls in every sandbox, because the session keyring is inherited and holds tokens such as Kerberos tickets. The sandbox gets a hosts file that names only `localhost`.

The profile enumerates its system paths per operating system and keeps them narrow: binaries and libraries, plus the specific `/etc` entries name resolution and TLS need. It never mounts all of `/etc`, which can hold package index tokens such as `pip.conf`, or `/opt` and `/srv`, where self-hosted runners keep checkouts.

Where Struo can't enforce this, as on Windows today, the step refuses to run, just as `network = "deny"` does. On Linux the sandbox needs unprivileged user namespaces, which some CI images restrict, so the CI guide names the runner setting that allows them. It also says that a loop which waits for an approval needs RFC 0028's durable host, because run state doesn't survive between CI jobs.

Toolchains come from the trusted side, and only the parts that are needed. The paths are the `[toolchains.*]` roots and the real install directory of every tool the base graph resolved from the host `PATH`, both taken from the definition revision, plus, for an agent, the harness binary root its module declares. A candidate's graph never adds one. Within each root, the toolchain kind declares in Starlark which subpaths to expose, such as a toolchain's `bin` and library directories or a package registry's downloaded sources. Then `CARGO_HOME/credentials.toml`, `GRADLE_USER_HOME/gradle.properties`, and similar files stay hidden even though their roots are visible. Struo refuses a root that is, or contains, a home directory. Kinds must resolve past version-manager shims to the real install directory, such as the sysroot `rustc --print sysroot` reports for a rustup proxy. Today's Rust and JavaScript kinds stop at the shim, so they need that change. When a kind declares no subpaths for a tool resolved from `PATH`, Struo mounts only the resolved executable and the library directories the kind declares, and it refuses a prefix such as `/usr/local` as a root.

Processes find those toolchains through the environment Struo already resolves for actions: `PATH` entries pointing at real install directories rather than shims that need the user's configuration, and each toolchain's home variables, as the toolchain kinds declare them. So a writer agent can run the project's own build and tests before it finishes. Each sandbox gets a private, empty `HOME` and `TMPDIR`.

Package managers write into their own homes, such as Cargo's index and package lock under `CARGO_HOME`. So a toolchain kind also declares its writable cache subpaths. Struo mounts each one as a copy-on-write layer that is discarded when the step ends: overlayfs on Linux, clonefile copies on macOS. The layer's lower directory is a cache Struo keeps per workspace for loops, outside `.struo/`. Only verb steps at people's commits write to it, including a fetch Struo runs at the base commit when a run starts. Agent steps never write to it, even at a person's commit. On Linux, the layer is an overlay mount, which needs bubblewrap 0.10 or later and a kernel that allows overlayfs in user namespaces; Struo refuses to run without them instead of falling back to copying. A layer's writes go to a scratch directory outside every path the sandbox shows, and Struo deletes it when the step ends. On macOS, a clonefile copy needs APFS, and Struo refuses on other file systems. It's never the user's own cache, which holds other projects' private packages. Nothing a step writes is shared with a later step or round, so an earlier round can't plant a modified package that makes a later test pass.

Some tests need a host service the sandbox can't contain. iOS simulator tests, for example, ask CoreSimulatorService to launch the code under test in a process that runs as the user, outside Struo's sandbox. Through it, candidate code could read the user's forge credentials or install a login item. A target kind declares the host services its actions need, by Mach service name or socket path. At a candidate, Struo runs those actions only on a remote provider whose machines are single-use, such as Tuist's macOS sandboxes, and refuses them on the loop host with a diagnostic that says so. No loop setting lifts this.

On macOS, Seatbelt has no process namespace, so a child that daemonizes can outlive its step, and launchd adopts it, so parentage can't find it. Its sandbox stays, though: each step's profile allows lookups of one Mach service name derived from the step, which nothing provides and no other sandbox allows. When a step ends, Struo finds every sandboxed process that is allowed that name and denied a control name next to it, which rules out sandboxes that allow every name. It stops and then kills those processes until none is left, and fails the run if any survives five seconds. Before each verb step, it checks that the worktree's tree id still matches the commit.

### Harness configuration

A harness module generates the agent's configuration from values in the definition revision, such as the model, the proxy URL, and the MCP servers the loop allows. It never copies the user's own configuration files. Those files hold OAuth credentials and MCP tokens that Struo never resolved and couldn't scan for. Struo discards writes to the generated files when the step ends, so an injected agent can't plant a hook for a later step.

Harnesses also read configuration from the project itself, such as `.claude/settings.json`, `.mcp.json`, `.codex/`, or `.amp/settings.json`. A file committed there could turn on the provider's server-side fetching for the next agent, or add a hook that runs when the developer opens the branch. So a harness module declares its project configuration paths, and they become protected paths. Its generated configuration turns off loading project settings, and Struo refuses a harness whose module can't do that. Instruction files such as `AGENTS.md` stay readable as data, and the harness guide lists which harnesses support this.

### Environment

Every sandboxed process starts from an empty environment, plus the toolchain variables above and the literals its harness module or action declares. At a candidate, Struo forwards a host value only for names in the loop's `pass_env` list, and putting a secret's environment variable on that list is a load-time error. Struo refuses these at candidates with a diagnostic:

- `run_action(inherit_parent_env = True)`;
- `sandbox = "off"`;
- script `# struo env` lines that name other variables;
- `authorization_env` on `fetch_response` and `download_file`.

Otherwise a candidate could add `env = ["GITHUB_TOKEN"]` to its own target.

Some actions run inside the Struo process rather than in a child, such as downloads, fetches, Git acquisition, host file materialization, and archiving. A candidate could point them at the host: `authorization_env = "ANTHROPIC_API_KEY"` on a download to its own server, or `git_acquire` from a `file://` URL into another checkout. So at a candidate, Struo runs only the in-process action kinds on an allowed list, and runs every other kind inside the candidate sandbox. Allowed kinds take no `authorization_env`, no `file://` URLs, and no absolute host paths. Their network goes through the loop's `allow` list without credentials, and they never follow symbolic links. A new in-process action kind runs sandboxed at candidates until someone adds it to the list. The loop host's own credentials, such as a cache token or a CI job's forge token, are never in any sandbox's environment.

### Placement

A candidate can't choose where its code runs. Every action at a candidate goes to the candidate execution binding or the local candidate sandbox. A script's `# struo remote` header, a target's placement, an infrastructure entry with `kind = "local"`, and `--compute` are ignored or refused at candidates, so candidate code can't reach the trusted execution binding or an unsandboxed local executor.

### Graph loading at a candidate

To find a candidate's test obligations, Struo loads the candidate's graph. That evaluates Starlark the agent wrote, `host_cached_command` probes, host file reads, and resolvers, some of which, such as Gradle configuration, run arbitrary build code. At a candidate, all of that runs in the candidate sandbox, under the same filesystem, environment, and network rules as its actions. Host reads see only the sandbox's view. Every cache the load writes, including probe results, Git checkouts, fetches, and deferred expansions, stays with the run and never enters the host's caches, so a candidate can't plant an answer that a later trusted load would reuse. The base graph loads from the definition revision as it does today. RFC 0028's union of base and candidate obligations is unchanged, and RFC 0030's guide says that sandboxed loading makes each retry slower.

### When a sandbox refuses

A sandboxed tool that hits a blocked host, a hidden path, or a denied socket usually reports its own error, such as "connection refused". When a sandboxed step fails, Struo adds to the step's summary every proxy and sandbox denial from that step, each as a structured `Diagnostic` with a repair, such as adding `index.crates.io:443` to the allowlist. A repair that changes the definition says the change fences the run, so the run starts again.

## Secrets

### Declaring and binding

A secret is a name and one or more sources, declared in a definition revision file. The name says what the secret is for; the sources say where it can come from:

```python
# loops/secrets.star
load("@struo//secrets/onepassword.star", "onepassword")

model_key = secret("anthropic", source = secret_from_env("ANTHROPIC_API_KEY"))
forge_write = secret("forge-write", sources = [
    secret_from_user_config(),                        # a machine may name its own source
    secret_from_env("STRUO_FORGE_WRITE"),             # CI sets this from its own secret store
    onepassword("op://eng/struo-bot/token"),          # laptops read it from 1Password
])
forge_read = secret("forge-read", source = secret_from_env("GITHUB_READ_TOKEN"))
```

Rust provides three generic sources, plus `secret_from_user_config()` below:

- `secret_from_env(name)` reads a variable from the loop host's environment.
- `secret_from_command(argv, timeout_seconds = 30)` runs a command on the loop host, with the loop host's environment, and reads a bounded amount of its stdout.
- `secret_from_file(path, json_path = None)` reads a file outside the workspace, or one string field of a JSON file.

Source modules build on these:

- 1Password through `op read`, which in CI reads its service account token from the job's environment;
- AWS Secrets Manager;
- HashiCorp Vault;
- the macOS keychain through `security`;
- `gh auth token`.

The same loop runs in different places, and each place keeps its credentials differently. Struo uses the first available source the definition lists, on the machine running the loop. A source is available when its environment variable is set, even to an empty value, which then fails; when its file exists; or, for a command, when its program is installed. An available source that fails to produce a value fails the step, and Struo doesn't fall back to the next source, so a broken 1Password session or an empty CI variable is never silently replaced by another credential.

`secret_from_user_config()` lets a machine choose its own source for that secret, such as a developer who keeps the token in their keychain instead of 1Password. It is available when `~/.config/struo/config.toml` has an entry for the secret's name:

```starlark
secret(
    name = "forge-write",
    source = {"command": ["/usr/bin/security", "find-generic-password", "-s", "struo-bot", "-w"]},
)
```

An entry's `source` sets exactly one of `env`, `command` (with an optional `timeout_seconds`), or `file` (with an optional `json_path`), and a malformed entry fails every command that reads the user configuration, as other mistakes there do.

This follows the existing rule that `~/.config/struo/config.toml` defines machine-specific infrastructure that a manifest binds by name, without becoming a second layer over the manifest. The definition opts each secret in, and an entry for a secret whose sources don't list `secret_from_user_config()` fails to load. The user configuration can't add a secret or change who consumes it.

The workspace must not decide which source wins. A command source's program is an absolute path, or Struo resolves it against `PATH` with every workspace and worktree directory removed, so a candidate's `bin/op` never runs. The program runs from the filesystem root with that same `PATH`, and without variables that name a workspace directory, so an interpreter or helper it starts by name, such as the `node` a `#!/usr/bin/env node` launcher finds, can't come from the workspace either. Files that change the loop host's environment when someone enters the workspace, such as `.envrc` or a version manager's configuration, are protected paths. A kind in the built-in prelude declares each such file, and the file stays protected even when the project's graph doesn't use that kind, because the developer's shell may read it anyway. So an agent's commit that adds `STRUO_FORGE_WRITE` to one fails right after the edit and is never pushed. The definition is protected, and the user configuration is outside every sandbox. Whichever source Struo uses, every rule that depends on the value still applies to it: forge identity and scope checks, the equal-value check, and approval exclusion. A team that keeps its secrets in a manager declares it once in the root manifest, such as `[secret_providers.team]` with `kind = "onepassword"` and its vault, and a secret names an item with `secret_from_provider("team", "struo-bot/token")`. The kind's Starlark module turns the reference into a generic source, usually the manager's own CLI call, which then follows every rule above; Rust names no manager. The definition is protected, so a candidate can't change the entry. Each resolution returns an access record next to the value: the run, step, attempt, and action it was resolved for, the secret's name, the source kind, the provider, and the time, with no value. Proxy audit records carry the same attribution. The authority report lists every candidate source, plus any override in the user configuration of the machine it runs on.

A source may set `ttl` so that Struo resolves it again during a long step. That is also how a harness module supports a subscription login: when the harness stores a refreshable access token where a command or file source can read it, the module declares that source with a short `ttl`, and the proxy sends the current token. Reading again doesn't refresh anything, so this works only while the token is long-lived or something on the loop host keeps it fresh, such as the harness running there interactively. A harness that keeps its login only inside its own process needs an API key, and its module's guide says so.

Consumers take the handle itself, never a name string: an effect as `open_pull_request(secret = forge_write)`, a harness as `claude(key = model_key)`, a registry upstream through the loop's `registry_secrets`. A harness module exports a default model secret read from its provider's usual environment variable, so a loop that changes nothing about the model declares no secret at all. A loop's secrets are exactly those its steps and settings reference, and the authority report lists them. Struo fails these at load time:

- A secret bound to both an effect and an agent upstream. An agent with a forge write token behind the proxy could approve or merge on the forge directly, skipping every gate. The diagnostic suggests declaring a separate read-only secret.
- An upstream without `methods` and `path_prefixes`.
- A secret whose environment variable is in `pass_env`.

Names and paths alone don't keep write access away from agents:

- Two declarations can share one source.
- `gh auth token` returns the developer's full-scope token.
- A forge's GraphQL endpoint takes reads and the approve and merge mutations at the same path.

So the rule rests on what a token can do, not what it's called. An upstream to a host that any effect in the run writes to, or to a host the forge module declares as part of the same forge, is a **forge upstream**, and the module that declares those effects must establish, through the forge's API, the identity of each forge upstream's token and that it can't write. Struo refuses a forge upstream when the module reports that its token can write or can't tell. Some forges don't let a token report its own permissions, so a forge module may mint the read token itself, such as an app installation token that requests only read permissions, which makes its scope known from how it was made. On GitHub that means a GitHub App, because neither Actions' `GITHUB_TOKEN` nor a fine-grained personal token can report its permissions, and the CI guide says so. At step start, Struo also refuses any upstream whose resolved value equals an effect secret's value. The guide tells users to create read secrets as read-scoped tokens.

The run records its secrets, with names and source kinds but no values, when it starts.

### Loop settings

Every security setting is an argument of `loop()`, in the definition revision:

| Argument | Type | Default | Meaning |
| --- | --- | --- | --- |
| `allow` | list of `"host:port"` or `allow(host, port, allow_private = False)` | Empty, plus the defaults of the loop's harness and toolchain modules | Hosts agents and candidate actions may reach through the proxy. One list for both. |
| `pass_env` | list of names | Empty | Host variables forwarded at candidates. A name bound to a secret is a load-time error. |
| `registry_secrets` | dict from a toolchain kind's registry upstream name to a secret handle | Empty | Binds the base graph's registry upstreams to secrets. |
| `work_branch_prefix` | string | `"struo/"` | Branches effects may push to, enforced by the forge module. |
| `budgets` | `budgets(...)` | See Budgets | Per step, per run, and per loop limits. |
| `max_concurrent_runs` | int | 1 | Runs of this loop at once. |

### Handles

In Starlark a secret is a handle that holds the secret's name and sources, never its value, so printing or comparing one reveals nothing: it prints as `secret("forge-write")`. Only three primitives dereference it:

- the header an upstream adds in the proxy;
- a request header in an effect's `http_request`;
- one environment variable of an effect command.

Secret values never go into argv, a file, a prompt, an action at a candidate, or a cache key. `fetch_response(authorization_env = ...)` already keeps the value out of Starlark this way; secrets generalize it.

### Graph actions

Secrets aren't only for loop steps. Any graph action can receive one, and every hand-over is recorded the same way, so a team can answer "who used the registry token, and where" for builds and loops alike:

```python
run_action(
    argv = ["publish"],
    secrets = {"REGISTRY_TOKEN": registry},
    outputs = [receipt],
    cacheable = False,
)
```

Analysis stores the declaration, and the action's environment holds a marker, `{{struo.secret:registry}}`, in place of the value, so the action's identity, its digest, and everything that prints it hold only the name. The executor asks for the value when it starts the process, through the action's output observer, which knows which action it watches. A cache hit or a skipped action asks for nothing. The observer asks the run's **secret broker**, the one authority for values in a run:

- It resolves each secret at most once per run, with the generic sources above, and remembers the values for redaction.
- It refuses a second declaration of the same name with different sources, so one name never stands for two credentials within a run.
- It publishes a `SecretAccessed` run event for every request, granted or not.

Rust knows the marker and the broker; which tool needs which secret is the target kind's business, in Starlark.

By default an action that uses a secret is uncached, because its output depends on a credential its cache key can't see. `run_action(secret_caching = ...)` lets the target kind choose otherwise:

- `"never"`, the default, keeps the action uncached. It suits effects, such as publishing.
- `"local"` leaves the secret out of the key and keeps results in the machine's local cache. A shared cache would hand a private download to anyone who can read the cache, credential or not; the local cache is readable only by people who already run as this user.
- `"identity"` resolves the secret before the cache lookup and replaces the marker with one that carries the value's fingerprint, so the key changes with the credential and only someone holding the same credential computes the same key. Results reach the shared cache only when the fingerprint key is shared; with a machine key they stay local, because no other machine could match them anyway.

Because an identity lookup depends on a credential the filesystem watcher can't see, a target holding one is never skipped by a build receipt or a recorded target outcome; every build reads the secret and looks the result up again. A remote execution binding is refused before the secret is read, not after.

Reading the value at graph load was considered and rejected: loading happens for queries, editors, and agents inspecting the graph, which would trigger manager prompts and record accesses for actions that never run.

An action that uses a secret runs on the machine that read the value: Struo refuses a remote execution binding, private artifact outputs, and `inherit_parent_env` for it, and refuses a marker anywhere but as a whole environment value. The executor redacts the granted values from the action's output before it stores, shows, or reports any of it, holding back the end of each read so a value split across two reads is still caught; failure messages are redacted too. Files the action writes are its own, as they are for any build step, and so is a stream it sends to a file. The broker resolves each name independently, so a slow source, such as a manager waiting to be unlocked, holds up only the actions that need that secret. At a candidate the broker grants nothing: agent-written code can declare a secret, and every request fails and is recorded.

### Resolving and keeping

Struo resolves a secret on the loop host when a consumer first needs it in a step, and holds it in memory until the step ends. It never writes a value to `.struo/`, run state, evidence, events, or CAS. A run waiting for approval holds no secrets, and resuming it resolves them again. In CI, `secret_from_env` reads the job's secrets. Struo refuses values shorter than eight bytes, because it can't scan for them reliably.

### Redaction and scanning

Struo keeps the values it has resolved in this process. It redacts each value, and its base64, hex, and URL encodings, from logs, transcripts, evidence, and live run events. Before any effect, it scans everything the effect would publish, including the pushed commit's added content, request bodies, and change request text, and refuses the effect when it finds a match. No approval overrides that refusal. The secret scanner the forge module declares runs as well, to catch credentials Struo never resolved, such as a key committed into the repository. Its findings can be overridden by an approval that lists them, just as protected paths can be, because pattern scanners report false positives.

Cancelling or fencing a run closes its proxy listeners and session tokens at once. After a leak, `struo query loop-audit` shows every step, request, and effect that used the leaked secret.

### Audit

Each resolution records the run, the step, the secret's name, its source kind, and the consumer, never the value.

Every request for a secret is a `SecretAccessed` run event, field 90 of the run event payload; fields 90 to 99 are reserved for security events. The client sends it only to an event server that lists `secret_access.v1` in its supported features, so an older server never receives a payload it can't store. It carries the secret's name, the outcome (granted, unavailable, or failed), the source kind and provider when granted, the reason when refused, and its subject:

- `SecretActionSubject`: the target, verb, action index, and attempt of a graph action, the identity `ActionAttemptStarted` carries.
- `SecretStepSubject`: the loop run, step, attempt, action digest, and lease epoch of a loop step. The server mints the loop run id, joins the step's revision through `LoopStepStarted` (RFC 0032), and drops records whose lease epoch belongs to a worker that lost the run's lease.

A granted record also carries the value's **fingerprint**, `hmac-sha256:` and the hex HMAC-SHA256 of the value, and its **version** when the source reports one. A plain hash would let anyone holding the records test a guessed value offline, which matters for short or patterned credentials, so the fingerprint is keyed. The root manifest names the variable holding a shared key, `[secret_fingerprints] key_env = "..."`, and every machine with that key computes the same fingerprint, so records match across machines and a provider holding the key can fingerprint a leaked value and find every run that used it. A machine without the shared key creates its own, readable only by its owner in Struo's state directory, and its records mark the fingerprint's scope as machine. The name isn't part of the HMAC, so one value used under two names has one fingerprint. Versions come from the source's own output: command and file sources take a `version_json_path` next to `json_path`, and the Vault and AWS provider modules use it, since one CLI call returns both. 1Password's `op read` and Google's `versions access` return only the value, so their records carry no version. Records carry the version in the clear, so a version must be at most 128 characters of `[A-Za-z0-9._:-]`, can't name the same field as the value, and can't contain it; anything else fails the read, which keeps a refresh token or a mistyped path out of the records. The shared fingerprint key is removed from the environment sources and their commands see, and a machine key readable by anyone but its owner is refused.

The server, such as Tuist, records these next to the run, so tracing a leak goes from the secret to every action and step that received it. `struo query loop-audit` and an MCP read tool list these records alongside proxied requests and effects. Unlike swamp, which audits reads only when a vault opts in, Struo always records them: a loop resolves a few secrets per step, not thousands.

### Why Struo has no vault

Swamp's built-in vault encrypts secrets with a key kept in a file beside them, or derived from an unencrypted SSH key on the same disk. Teams move to a secret manager anyway. A Struo-owned encrypted store would add a dotfile and a second configuration layer, which the project rules forbid, and would protect little against a process running as the user. Struo resolves from the stores people already use, and a developer working alone uses the environment or the keychain module.

## The credential proxy and egress

The loop host runs one proxy per run. Each sandboxed step gets its own listener, bound to that step's policy and closed when the step ends. The proxy has two modes.

**Upstreams** add a credential. A harness module declares them:

```python
upstream(
    "model",
    url = "https://api.anthropic.com",
    header = "x-api-key",
    value = "{secret}",
    secret = key,  # the handle claude(key = ...) received, or the module's default
    methods = ["POST"],
    path_prefixes = ["/v1/messages"],
)
```

The module points the harness at the proxy through the harness's own base URL setting, with a placeholder key. The harness speaks plain HTTP to the proxy over a channel only the sandbox can reach. The proxy speaks TLS to the upstream and verifies it against the system roots. Struo installs no certificate authority and intercepts no TLS.

**The egress allowlist** tunnels HTTPS to listed hosts with `CONNECT`. It adds no credentials. Tools find it through the standard proxy variables.

An allowlist entry is a host and port, not a URL prefix, which answers RFC 0028's open question. Inside a tunnel, the proxy sees no paths. Method and path rules therefore exist only on upstreams.

The sandbox has no other network access. That includes DNS: the proxy resolves names, which closes DNS exfiltration. A tool that ignores the proxy variables fails rather than reaching around the proxy. On Linux, the sandbox has its own network namespace, and the proxy's Unix socket is mounted into it, with a loopback forwarder for tools that only speak TCP proxies. On macOS, Seatbelt allows only outbound connections to the proxy's loopback port, and a per-step token in the proxy URL stops other processes from using that listener.

Every agent step goes through the proxy, not only code-changing steps and steps that read untrusted text, as RFC 0028 had it. The repository itself can carry injected instructions, so the narrower rule protected little. A candidate action that declares `network = "unrestricted"` gets the loop's `allow` list instead. `deny` and `bind-only` keep their meaning.

The proxy applies its rules before it acts on a request:

- It checks a `CONNECT` host against the allowlist before resolving it, so a lookup for an unlisted name never leaves the machine.
- It refuses names that resolve to loopback, private, or link-local addresses, so an allowlisted name can't be pointed at a local service.
- It refuses paths with `.` or `..` segments, empty segments, backslashes, or encoded dots, slashes, and backslashes, and matches `path_prefixes` by whole segments.
- It refuses a tunnel whose TLS server name differs from the `CONNECT` host, which limits domain fronting. It also refuses a ClientHello that offers Encrypted Client Hello, repeats an extension, or names more than one host, since each can hide the real server name. Chromium sends a placeholder ECH extension by default, so a browser in the sandbox needs ECH turned off.
- It refuses a request body that repeats a JSON key, so the body policy and the upstream read the same request.

Hosts are compared after normalizing case, trailing dots, ports, and IP literals. An allowlist entry reaches private addresses only when it sets `allow_private = True`, as an internal package mirror needs, and loopback only with an explicit port. Link-local addresses are never reachable, and neither are the cloud metadata and host-agent services outside the link-local ranges. NAT64 and IPv4-compatible IPv6 addresses are judged by the IPv4 address they carry. The proxy connects to the exact address it checked. The authority report shows every such entry. The proxy sends its own outbound traffic through the loop host's proxy settings, taken from its environment or user configuration and never from the workspace, which corporate networks and some self-hosted runners require. Behind such a proxy, the corporate proxy resolves names, so the private-address rule can't be enforced, and the docs say so.

Candidates and agents may need credentials too, for a private package registry. A toolchain kind may declare a named registry upstream: GET only, with path prefixes, and bound to a secret through the loop's `registry_secrets`. The kind reads the registry's URL and whether it is on a private address from the base graph at the definition revision, such as a target attribute or the ecosystem's registry configuration file, never from a candidate. `struo query schema` and the authority report list each kind's upstream names, and a `registry_secrets` key that names no upstream, or an upstream that needs a secret and has none, fails when the loop loads. The kind also points its tool at the proxy for that registry, for example through the registry setting in the tool configuration it generates, so a lockfile URL naming the registry's own host reaches the upstream, not a bare tunnel. When a denied host matches an upstream's URL, the denial's repair names the upstream, not the allowlist. An upstream may set `allow_private = True` for a registry on a private address. Registry upstreams come only from the base graph at the definition revision; a candidate's graph never adds or changes one. Every upstream rule applies to them too: no secret shared with an effect, the forge-upstream write check, the equal-value check at step start, and identity exclusion from approvals. The proxy refuses request bodies on GET-only upstreams and strips method-override headers. The authority report lists each registry upstream as a secret that candidate code can use to read.

The proxy never follows redirects itself, and never attaches a credential to the host a redirect names unless that host is also the upstream.

An upstream's credential is only as narrow as the requests it carries. Any process in the agent sandbox can reach the proxy, including a dependency's install script, and a model request can ask the provider to fetch a URL or call an MCP server on its own servers. So a harness module declares a body policy for its model upstream as an allowlist: the top-level JSON fields and the tool types a request may carry. The proxy refuses anything else, so a newly released server-side tool or MCP connector is refused until the module or the loop lists it. The policy is a generic list of JSON paths and permitted values; Rust knows no provider's request format.

### Budgets

Each step has budgets for requests, bytes sent and received, and wall time, and exceeding one fails the step. Each run has the same budgets in total, and each loop has them per day, so an attacker who opens hundreds of issues spends at most the loop's daily budget. `max_concurrent_runs` caps parallel runs. Per-loop limits only hold where something keeps them between runs, and CI loses run state between jobs. So a run started by a trigger needs RFC 0028's durable host and refuses to start without one. Runs started by hand in CI rely on the CI provider's concurrency groups and the model provider's spend limits, which the CI guide tells users to set. A CI workflow that starts `struo run` from an issue event counts as such a run, so only the spend limit caps it. Triggers ignore events authored by any effect identity, so a loop that opens an issue on failure can't trigger itself. Refused requests count against the request budget too, and request and response headers count as bytes. The audit records each request's step, upstream or host, method, path for upstreams, status, and byte counts. A step's audit is bounded: requests without the step's token have a small allowance of their own, so they can't push forwarded requests out of it.

Limits the docs must state:

- An allowlisted host that accepts user content, such as a code-hosting site, is an exfiltration channel. Keep allowlists narrow, and prefer upstreams with path rules.
- A tunnel accepts any method, so a writable internal mirror on the allowlist lets a candidate publish packages that trusted builds later install. Reach mirrors through GET-only upstreams instead.
- The model provider receives whatever the agent sends it.
- The proxy checks only the first ClientHello in a tunnel. After a TLS 1.3 HelloRetryRequest, a client sends a second one, which the proxy forwards unchecked. That matters only for a shared front that accepts a server name that changes between the two.
- Tools a hosted harness runs on its provider's servers, such as web fetch, are outside the proxy. The body policy refuses requests that ask for them, but a provider that turns them on by default, without a request field, is outside Struo's reach.

## Untrusted content

Agent outputs, loop inputs, trigger payloads, content a forge module observes (such as comments), and adopted commits are untrusted. Struo enforces where they may go with static rules the validator checks when the loop file loads, not by tracking values at run time.

Untrusted text reaches an agent only as a labeled data block in its prompt, never spliced into the policy text. It reaches the repository only as a commit, which becomes a candidate, and the loop host only as schema-checked evidence.

Effect schemas mark each field `content` or `destination`. A `content` field, such as a change request's title and body, may take agent output, after the secret scan and a size limit. A `destination` field, such as the repository, remote, branch, base, or the change request to merge, takes only:

- a literal from the definition revision;
- a value the effect itself observed, such as the change request it opened;
- a loop input whose schema types it as an identifier, such as an issue or change request number.

Agent output can't reach a destination field. The repository, the remote, and the base always come from the definition. Branches an effect pushes to are named under a prefix the definition sets and the forge module enforces, so a loop input of `main` can't make an effect push an agent's commit there.

An effect's `observe` finds its own work only by facts an agent can't write: a change request authored by the effect identity, whose head is the branch derived for that run. Struo strips operation markers from `content` fields, so text an agent writes can't make another run's `observe` adopt it.

The forge's own CI is a second place candidate code runs. Pushing an agent's branch into the base repository triggers the repository's workflows, which on many forges give same-repository branches the repository's secrets. So a forge module pushes candidates where forge CI treats them as untrusted, such as a fork named by a literal in the definition, `open_pull_request(secret = pr, fork = "struo-bot/repo")`, or refuses to push when a workflow that holds secrets triggers on the work-branch prefix. It checks those workflows at the definition revision when the loop loads, and the diagnostic names the workflow file, so the refusal comes before any agent spends tokens. It checks again before each push, against the base branch as it is then, because a workflow merged mid-run takes effect on the next push. The forge guide warns that a workflow which runs a fork's head with the repository's secrets, such as GitHub's `pull_request_target` checking out the head, defeats this.

Effects never run inside a candidate's tree. Struo pushes from a clone it owns, with pinned configuration, so a candidate's `.lfsconfig` or similar file can't redirect where content goes. Effect commands receive content as a file or on stdin, never in argv.

What runs and with what authority never depends on untrusted values:

- the targets, verbs, and configurations a step runs (RFC 0028's validator);
- the secrets a step gets and the hosts it may reach;
- approvals, protected paths, and `else_back_to`;
- whether a step a `require` names is skipped. A `when` condition that reads an untrusted value, such as the candidate's diff in `touches("auth/")`, a label observed on the forge, or agent output, may skip only steps no `require` names; a skipped step that a `require` needs counts as pending, not as holding. Otherwise an agent could reach `auth/` behavior from code outside `auth/`, or anyone could add a label, and skip the review meant to guard it.

An agent may choose among candidates that each satisfied the same `require`, as RFC 0030's `pick = "judge"` does, because every choice already passed the same conditions.

Inputs are JSON and are never evaluated, which is swamp's lesson about inert inputs. An `inputs` schema can't declare a secret field, and Struo refuses an input whose value matches a resolved secret. Swamp documents that a secret passed as an input persists in cleartext.

## Approvals and acting identity

RFC 0028's provenance stays: `local` approvals satisfy local gates only, and effects need an approval the forge module observes. These rules join it:

- **No identity an agent's work runs through can approve.** The forge module reports the identity of every forge secret in the run: each effect's acting identity, such as a bot account, and each forge upstream's token. An approval from any of these never satisfies `approved_by`, whatever the condition says. An agent influences everything the effect identities write, and it can send requests as the upstream identities. Swamp's approvals come from swamp principals, not from identities on the external system, so it has no counterpart to this rule. Struo warns when such an identity belongs to an `approved_by` group, because that person's approvals would then be ignored, and the guide recommends a bot identity for read tokens.
- **A pusher can't approve their own push.** A forge approval doesn't count from anyone who pushed or authored a commit Struo didn't author between the merge base and the head, whether the run adopted it or started at it, as GitHub's rule about the most recent push does. Here a commit counts as Struo's only when run state records it or Struo's signing key on the loop host signed it, never because of its trailer; every other commit counts as a person's, and the forge module reports who pushed it. A push to the work branch therefore needs a second person's approval.
- **An approval that can never come fails.** When every member of an `approved_by` group is excluded, the condition fails with the reason, such as "approval by acting identity `alice` is ignored", instead of waiting forever. This is what a solo developer sees when effects act as their own `gh auth token`, and the repair is a bot identity such as a GitHub App.
- **Excluding the run's starter is an option.** `approved_by("maintainers", exclude_starter = True)` lives in the forge module. A solo developer approving their own run is the common local case, so it isn't the default, just as swamp lets a runner approve unless `approve` is granted separately.

Forge modules should use separate secrets for opening a change request and for merging. A forge module can require it with a load-time diagnostic. Struo authors agent commits under an identity the forge module configures and signs them with a key that stays on the loop host, so approval rules can tell its commits from forged ones after run state is lost.

A failed merge that is retried evaluates every `require` before it again, so a retry never merges on a decision made before the head or the evidence changed.

## Modules and authority

A module holds authority when it declares secret sources, upstreams, allowlists, effects, or approval conditions. The definition revision pins every module by content digest (RFC 0028), and protected paths keep candidates from changing them.

When Struo loads modules from outside the repository, as registry-published target kinds will be, a loop may load an authority-holding module only from a source the root manifest trusts, pinned by digest and never resolved automatically. This follows swamp's trusted collectives.

Command sources and effect commands run unsandboxed on the loop host, so authority must be easy to see. `struo query loop-authority <loop>` and a matching MCP read tool list everything a loop can do with credentials:

- secrets and their sources;
- upstreams, allowlists, and budgets;
- effects and their destinations;
- every command the loop can run on the loop host;
- the approvals it requires.

An agent can read this report but can change it only through a candidate that fails the protected-paths gate.

## Remote execution boundary

RFC 0030 runs candidate actions on a separate candidate execution binding and agent sessions on execution providers that support them. This RFC and RFC 0030 agree on these conditions:

- **Capabilities never come from the candidate.** A provider's isolation and egress capabilities default to what its adapter declares built in. A generic Remote Execution API service gets them only from the definition revision's root manifest, which is protected, or from user configuration. Struo never reads the candidate's manifest for them.
- **Remote candidate actions follow the candidate rules.** They get no secrets and an empty environment plus `pass_env`, and they run only on `[infrastructure.candidate_execution]`. Its credential stays on the loop host. The provider must isolate each action, and on a provider that reuses workers, candidate workers must be disjoint from the pool that runs trusted actions. They're sent with a per-run salt and `do_not_cache`, and their results are recorded only in the run store, which only Struo writes.
- **Today the guarantee rests on Struo.** Remote execution uploads inputs to the same content store, so the binding needs a credential that can write content but not action results. Tuist and most Remote Execution API services don't offer that scope yet. Until they do, the guarantee rests on Struo never publishing a candidate's results, with the per-run salt as a backstop, and the docs say so.
- **Network needs a declared guarantee.** A candidate action that needs the network goes only to a provider that declares it enforces egress, by denying it or by routing it through the loop's allowlist. Otherwise Struo refuses the action with a diagnostic and never falls back to another executor. It runs locally, under the allowlist, only when the definition binds candidate execution to local. Per-action isolation stops one action from tampering with another, but not from sending the source code out. Tuist's Linux workers can't deny the network today, so candidate actions that need it are refused there.
- **An agent session gets the worktree and nothing else.** A provider qualifies for sessions when its adapter declares a long deadline, one reverse channel to a loopback port inside the machine, and no other egress. Through that channel, the harness reaches the proxy with a per-step token that's bound to the step's upstreams, allowlist, and budgets and expires with the step. A provider without all three is refused before anything is allocated. The returned tree is treated exactly as a local agent's output.
- **Workers and session machines get no secret values.** Swamp sends each step its resolved secrets and, by default, the orchestrator's environment.

## What lives where

Rust gets generic pieces:

- the allowlist-built agent and candidate sandbox profiles, tracking every process a step starts, and the worktree check;
- sandboxed graph loading at candidates, the allowed list of in-process action kinds at candidates, copy-on-write cache layers, and candidate detection at a run's start;
- secret handles, the three generic sources, resolution, redaction, encoded scanning, and audit;
- the proxy, with upstreams, the `CONNECT` allowlist, budgets, and audit;
- the `content` and `destination` field rules;
- the rule that forge identities never approve, and the refusal of forge upstreams that can write;
- provider capability checks;
- the authority report.

New Starlark globals:

- `secret`;
- `secret_from_env`, `secret_from_command`, `secret_from_file`, and `secret_from_user_config`;
- `upstream`;
- `http_request`, for effects;
- the effect field kinds;
- the declarations toolchain kinds use for exposed subpaths, writable cache subpaths, environment variables, host services, and registry upstreams;
- the declarations harness modules use for project configuration paths.

These go into the public Starlark modules reference with the change that adds them.

Starlark owns everything that names a tool or service:

- secret source modules for 1Password, cloud secret managers, the keychain, and `gh`;
- toolchain kinds, with the subpaths, caches, and variables each toolchain needs, the host services its actions use, and their registry upstreams;
- harness modules, with their upstreams, base URL variables, placeholder keys, generated configuration, and default allowlists;
- forge modules, with their effects, the identity and scope checks for every forge secret, branch prefixes, scanners, protected paths, and approval conditions;
- tracker adapters.

## Implementation slice

This follows RFC 0028's slice:

1. With review-only agent steps (0028 step 3): the allowlist-built agent sandbox with declared toolchain subpaths and generated harness configuration, secret handles with `secret_from_env`, proxy upstreams and the allowlist for every agent step, transcript redaction, and the audit of resolutions and requests.
2. With code-changing steps (step 4): the candidate sandbox for graph loading, actions, and command edits; the environment, in-process fetch, placement, and network rules at candidates; candidate detection at a run's start; and the run store never mounted.
3. With approvals (step 5): forge identities never approve.
4. With effects (step 6): `http_request`, `content` and `destination` fields, branch prefixes, pushing from a Struo-owned clone, the encoded-value scan, `secret_from_command` and `secret_from_file`, separate effect secrets, and the authority report.
5. With remote candidates and agent sessions (RFC 0030): provider capability declarations and the per-step token on the reverse channel.

## Open questions

- Should a local approval be able to require a hardware-backed signature, such as an SSH signature from a FIDO key that needs a touch, to tell a person from a process running as them?
- Token budgets need each provider's usage format. Is a harness-module hook on proxy responses acceptable, or are request and byte budgets enough?
- Which Mach services do TLS clients need under the macOS profile? Before the baseline is fixed, Struo's tests should run TLS from git, curl, Go, Swift, and each supported harness against a package registry with the keychain services denied.
- Seatbelt is deprecated on macOS, though it still works. What replaces it for the agent sandbox?
