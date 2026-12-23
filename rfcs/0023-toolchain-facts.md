# Toolchain facts

Status: proposed

Let a client load a graph whose toolchain cannot run on that client, such as an Xcode graph on Linux. Graph loading reads checked-in toolchain facts instead of running the toolchain. A separate command produces the facts on a machine that has the toolchain. Before any action that uses the toolchain, a Struo helper on the executor checks the installed toolchain byte for byte against the evidence those facts recorded.

## Motivation

The Apple target kinds make about 280 host calls while loading a graph, across `xcode.star` and the `apple*.star` modules. Some read workspace files through `find` and `plutil`. Others ask Xcode about itself: `xcodebuild -version`, `xcrun --show-sdk-path`, `xcrun --find` for about a dozen tools per SDK, and `SDKSettings.plist`. On Linux the `xcode` seed therefore stays unloaded. Queries, validation, affected-target selection and builds of Xcode projects all need a Mac client, even when a Mac executor could run every action that uses Xcode.

Bazel has the same limitation for a structural reason. Repository rules and module extensions run in the client's Bazel process, and Bazel's FAQ answers "Can repo rules be run remotely?" with "No; or at least, not yet". rules_swift's workaround for Linux clients is a BUILD file generated on a Mac and checked in. Buck2 avoids the problem because analysis cannot run commands. `apple_toolchain` takes the Xcode version, build, SDK version and SDK path as attributes, SDK modules are declared targets, and `xcode_command_alias` runs a separately built checker before every Xcode tool.

The same shape applies outside Apple: an MSVC graph loaded on Linux, an Android NDK pinned for reproducible queries, or a compiler that only exists on GPU workers.

## Scope

This RFC adds a generic facts contract, its CLI and MCP surfaces, and an execution guard. It depends on work it does not include:

- **Reading workspace files without a Mac.** Directory walks replace `find`, and an in-process parser reads OpenStep `project.pbxproj`.
- **Moving probes that depend on workspace state into actions** with [deferred action planning](0009-deferred-action-planning.md). For Xcode these are Swift package metadata, `intentbuilderc -dryRun`, and the `swiftc -typecheck` probe that derives edges for vendored XCFrameworks.
- **Two gates from [executor hardening](0014-executor-hardening.md)** that are listed as remaining work there. One is duplicate-safe remote actions. The other is a single output publication claim per action key, which [executor failure modes](0014-executor-failure-modes.md) requires before racing or resubmitting an action. Until both land, only Struo-managed executors run guarded actions, and lost responses are not retried. A **Struo-managed executor** is one where Struo's own process supervises the command: the local host, a locked worker pool like the one the Sprites provider offers today, or single-use Tuist macOS sandboxes, where Struo uploads the guard with the action and reads its marker back before accepting outputs. The local host is an executor with exactly one root-path group, the roots it locates, and placement properties that `placement()` derives from its located evidence. The local host has no long-lived supervisor today, so each invocation's process acts as the supervisor for its own lifetime. It hashes each root once, remembers the digest with the metadata of the evidence it covered, and for every later check compares only that metadata, as described under the guard helper. Nothing persists across invocations. A later local daemon could hold verified roots, or watched ones, across invocations. Local actions run as the user who owns that cache, so it protects only against honest mistakes, as the trust section describes.
- **Remote placement of graph actions**, which [executors and resource domains](0014-executors-and-resource-domains.md) still governs. The guard closes one of its stated gaps: graph actions currently carry paths resolved on the client.
- **A macOS executor.** Tuist macOS sandboxes are the first: each action boots a single-use sandbox, so there is no retained pool and no worker to exclude. The Tuist REAPI adapter still pins Linux, and the worker pools are Linux.

The work therefore lands in three milestones:

1. **Facts on any client.** A Linux client loads, queries and validates Xcode graphs from committed facts. Refresh and guarded builds run on a local Mac.
2. **Linux client, remote Mac.** A Linux client builds with guarded actions on a Struo-managed macOS executor. Tuist macOS sandboxes implement it. An executor declares root-path groups in its `toolchain_roots` property, and the client pins each located root of a path-dependent action to the first group that has it before placement. Each covering group is its own placement with its own key; a `toolchain_unavailable` from the guard re-keys the action with the next group and excludes the rejected group for the rest of the invocation, since a single-use sandbox's workers all come from one image. `struo edit refresh-toolchain-facts --executor` probes one worker of such an executor through a guard session, so every phase runs on the same machine. Retries after infrastructure failures spend from one budget per invocation, 32 retries and 10 minutes. A worker that fails staging, or a creation the provider refused with 429 or 503, is replaced up to three times per action, and five infrastructure failures in a row open a breaker for the executor's workers. Refusals do not count toward it. After a one-minute cooldown it admits one probe claim, which closes it on success and opens it again on failure. A process that serves several invocations, such as `struo mcp`, starts each tool call with a fresh budget, closed breakers and no rejected groups. Release archives ship the Apple silicon guard on every platform. Producer actions run as ordinary guarded actions on the executor the refresh measured, with the network denied, so the sandbox executor enforces network denial with the same Seatbelt rules as a local action. `--verify` and `check-toolchain-facts` take up to two `--executor` sources, with the host as the other; a sandbox's image identity is the image digest the service reports, and the host's is its machine name and OS build. A disagreement fails with `toolchain_facts_disagree`.
3. **Remote execution backends.** These run guarded actions after the two gates from RFC 0014 land.

Sections that describe remote execution backends apply from milestone 3.

Target kinds whose toolchain runs on the client keep using `host_command`, `host_cached_command` and `execution_tool`. Nothing has to migrate. The `infrastructure.execution.properties.apple` descriptor keeps describing Linux cross-compilation workers, which have no Xcode to guard. Mac workers use facts instead.

## Terms

- **Family:** a name a target kind defines, such as `xcode`. Rust never matches on it. Command Line Tools is a separate family, because its layout differs.
- **Instance:** a named root `struo.star` entry that selects one installation of a family.
- **Selector:** what an instance asks for, such as a version and build. The family defines its fields.
- **Root:** a named directory of an installation, such as `developer_dir`. A root is either located through its own locate rule or derived from another root by a relative path, so that roots inside one installation always come from the same install. Every path in facts is relative to a root.
- **Component:** a separately installed part with its own roots and evidence, such as an SDK platform, the Metal toolchain or a simulator runtime.
- **Evidence:** the files, globs and trees whose contents identify an installation, together with their digests.
- **Checked value:** a value the guard reads from a root-relative file, by key path in a JSON or property list file, such as `ProductBuildVersion` in `SystemVersion.plist`. The readers and their formats are versioned with the guard protocol. Checked values cover what has no files to digest, such as an OS build whose libraries live only in the dyld shared cache.
- **Execution identity:** the digest of the evidence a guarded action depends on, defined below.
- **Record:** the committed JSON answer for one instance.
- **Producer:** a Starlark function exported by the family. It declares the actions that compute a record and assembles the record from their outputs.

## Declaring instances

Instances are root-only, like `[infrastructures.<name>]`:

```starlark
toolchain(
    name = "xcode-26",
    family = "xcode",
    select = {"version": "26.4", "build": "17E192"},
    platforms = ["macos-arm64"],
    components = ["iphoneos", "iphonesimulator", "ios-runtime-26.4"],
    facts = "toolchains/xcode-26.facts.json",
    default = True,
)
```

`platforms` are Struo-defined `os-arch` values. Rust needs that vocabulary to pick the guard binary and the variant, so families cannot define their own. `components` lists the components the record contains. Refresh probes and records only those, so a worker that lacks a component the project does not use can still refresh. When `components` is omitted, the record contains the family's default components.

A target picks an instance through its `toolchain` attribute, which can vary by configuration like any other attribute. Otherwise it uses the family's only instance, or the one marked `default`. Auto-discovered native seeds follow the same rule. When several instances exist and none is the default, validation fails, and the repair sets `default = true` on one of them.

The facts file is generated data that `struo.star` references, like a native lockfile. It is not a second configuration layer and not a dotfile. Loading rejects a record whose family, selector or platforms differ from the instance. Selector fields that the family marks as checked values are not part of the record, because the guard checks them at execution instead. When an ecosystem lock such as `mise.lock` already pins the toolchain, `select` must be omitted, and the producer reads the pin from the lock. Validation rejects an instance that has both. `struo toolchain inspect` lists instances alongside the mise contract, and facts files join the toolchain components of the graph fingerprint.

## The record

```json
{
  "format": 1,
  "family": "xcode",
  "schema": "struo.xcode.facts.v1",
  "selector": {"version": "26.4", "build": "17E192"},
  "variants": {
    "macos-arm64": {
      "roots": {"developer_dir": {"env": "DEVELOPER_DIR", "candidates": ["/Applications/*.app/Contents/Developer"]}},
      "evidence": {"format": "v1", "entries": [...], "roots": {"developer_dir": "sha256:..."}, "digest": "sha256:..."},
      "components": {"iphoneos": {"roots": {...}, "evidence": {...}, "record": {...}}},
      "action_env": {"DEVELOPER_DIR": [{"root": "developer_dir"}], "TOOLCHAINS": null},
      "record": {...}
    }
  },
  "depends_on": [],
  "sidecars": [{"name": "sdk-modules", "path": "xcode-26.sdk-modules.<sha256>.json", "sha256": "..."}],
  "digest": "sha256:..."
}
```

- **`schema`** is a versioned string the family declares. A family may also declare older schemas it still `reads`. A record in an older readable schema loads with a warning; any other schema is stale. Editing the producer without changing the schema does not invalidate records.
- **`variants`** are keyed by execution platform. Each lists its roots, and each root has its own locate rule: an environment variable to check first, then candidate globs. The family declares these candidates. An executor may add candidates in its infrastructure properties, and those reach the guard through its manifest rather than the record, so the record stays the same whichever executor refreshes it. Locate rules are the only absolute paths allowed in a record. A root-relative path is normalized lexically and may not leave its root. A file outside a root belongs to another root.
- **`evidence.entries`** are root-relative files, globs and trees. For a glob or tree, the digest covers the sorted listing as well as the contents, so an added or removed file changes it. The family declares the entries; the producer cannot add any after phase 1. Commit rejects a record that names any path these entries do not cover. Evidence must cover what the tools load, not only the binaries: libraries, plugins and frameworks. A symlink in an evidence tree must resolve inside a root of the same record or of a `depends_on` instance, or validation fails, so tools cannot load bytes nobody checked. Each record names its evidence digest format, and every guard computes every earlier format, so a new guard protocol never makes committed records stale. `evidence.roots` holds one digest per root, covering the entries inside that root, because the guard locates and accepts each root separately. `evidence.digest` covers the format and those root digests. Struo computes it at commit, and loading rejects a record whose root digests do not produce it.
- A family whose installations legitimately differ between machines, such as the OS-provided `macos` family, may declare `multiple_sets = True`. Its variants then list several accepted evidence sets, sorted by digest, and its record body must not depend on which set produced it. A requirement on such a variant selects the set before placement: the local host uses the set it observes, and an executor's root-path group declares the set its workers have. The client puts that set into the key and the guard's manifest, and the guard accepts only that set. Any other set is `toolchain_unavailable`, which goes through the usual group re-keying. Such a requirement therefore selects a group even when the action is relocatable.
- For these families, refresh skips when phase 1's set is already listed. Otherwise it adds the set, runs phase 2 against it, and fails with `toolchain_facts_conflict` if the record body differs from the committed one, so a record never attributes fields to bytes nobody produced them from. Phase 1 prefers a worker whose set is not yet listed only when `--add-set` is given. `refresh --prune-sets` keeps only the sets that eligible executors currently observe or that a root-path group in `struo.star` declares, so the list does not grow forever. Validation rejects a group whose declared set is missing from the record. Two concurrent additions conflict like any other refresh, and rerunning one resolves it.
- **`components`** have their own roots, locate rules and evidence. An action names the components it uses, and `[]` means none. An undeclared component's roots are left out of the guard's manifest, so an action that names `[]` cannot resolve a placeholder into an undeclared component, and analysis rejects one that tries. A tool that finds a component on its own, without a placeholder, is not detected. Families should therefore set `action_env` so such tools look only inside declared roots.
- **`action_env`** maps environment variables to lists of root-relative paths, joined with the platform's path separator. A `null` value removes the variable. These values override what the action sets, and analysis rejects an action that sets one of these variables itself. This keeps tools that call `xcrun` internally, or that read `INCLUDE`, `LIB` and `PATH` the way MSVC does, on the checked installation.
- **`depends_on`** names other instances, such as a Swift toolchain that `TOOLCHAINS` selects inside Xcode. Dependencies outside any root, such as `/usr/bin/codesign` or the host compiler that `nvcc` calls, are modelled as instances of their own family, such as `macos` or `host-cc`. A family can mark selector fields as checked values. Such a field may list several accepted values, such as the macOS builds a team runs. A requirement with `identity = "values"` folds the value observed on the executor into the action key, and the guard reads it in step 2 and reports `toolchain_unavailable` when it differs. The client knows the value before placement: the local host reads it, and an executor declares it per root-path group. A team on several patch builds therefore gets separate cache entries per build rather than failures. A pool that updated its OS without updating its declaration is caught. Only such requirements add the placement requirement. Because the value comes from a root-path group, a requirement with `identity = "values"` selects a group the same way a path-dependent action does, even when the action is relocatable. Checked-value fields are left out of records and out of every comparison between a record and its instance, so editing them never requires or triggers a refresh.
- Sidecars are JSON, and their digests cover their canonical JSON, like the record's. A checkout that changes line endings therefore does not break verification.
- **`digest`** covers the canonical JSON of every other field. Struo computes it, and it only validates the file.

The **execution identity** of a guarded action is:

```text
H(family, evidence format, variant evidence digest,
  canonical action_env,
  sorted evidence digests of the components it uses,
  sorted execution identities of depends_on instances)
```

The producer's code and the selector's spelling do not change it.

Every field in a record is canonical JSON with sorted keys, and producers must emit sorted lists, so identical toolchains produce byte-identical records. Validation rejects any string that looks absolute, other than in a locate rule. A record is limited to 16 mebibytes, and a sidecar to 32 mebibytes. Larger data is split across several content-named sidecars, so every file stays well under hosting limits.

## Reading facts during analysis

`toolchain_facts(instance = None)` returns the record for the target's instance with all its variants, or `None` when the workspace selects no instance of the family. On `None`, a target kind falls back to host probes on a machine that has the toolchain. `toolchain_facts` never launches a process or contacts the network.

The first call in an invocation reads the record and every sidecar, verifies the format, schema and every digest, and records each file as an observation. If a sidecar is missing and the record's digest changed while it was being read, a concurrent commit raced the read, so the loader reads the record again once. The snapshot is held in memory for the rest of the invocation, including deferred expansion callbacks. A refresh or checkout during a build therefore never changes that build. The same committed files give the same graph, whether the load is cold or warm.

A record whose format, schema or evidence format is newer than this Struo understands fails with `toolchain_facts_unsupported`, and its repair is to upgrade Struo. Refresh never writes an older format or schema than the committed record, so clients on mixed Struo versions cannot rewrite a record back and forth. A missing, unparsable or older unreadable-schema record fails with `toolchain_facts_stale`. The diagnostic names the instance and the file, and its repair is the exact refresh command.

A developer whose local Xcode differs from the committed record gets `toolchain_unavailable` when building. The aggregated diagnostic names the repairs that fit the mismatch. For a different Xcode: install the recorded build, build on an executor that has it, or add a second instance for the local Xcode and select it through the `toolchain` attribute in the developer's configuration. For a checked value such as the OS build, add the observed value to the accepted list in `struo.star`. For an OS-provided evidence set such as `codesign`, refresh to add the set. It does not suggest refreshing the shared file as the only fix.

On a machine that has the toolchain, `toolchain_installed(instance)` compares the record with what is installed, using the same metadata comparison that the local host's verification uses. Its reads are not analysis observations, so changing Xcode never invalidates a recorded graph, which by design does not depend on it. It returns `None`. On a mismatch it emits a `toolchain_facts_mismatch` warning naming the refresh command. Starlark cannot branch on the result, so a Mac and a Linux client load the same graph from the same commit.

## Guarding execution

An action declares `requires_toolchain` as a list of `toolchain_requirement(instance, platform, components, identity = "evidence")` values; `identity` is `"evidence"` or `"values"`. `platform` selects the variant and is also the action's execution platform, so every entry must name the same platform. `components` is a required list, and `[]` means none. A `depends_on` instance is checked in the same platform's variant, and validation requires it to list that platform. The action digest includes each execution identity. `toolchain_identity` stays available, and both fold into the digest. A target kind should stop putting host-derived identities of guarded tools into `toolchain_identity`.

Placement uses capability properties that the family's `placement(selector, platform, components)` function derives, such as family, build, architecture and installed components. Executors declare matching properties for their workers in their `struo.star` infrastructure properties, as they declare their environment today. For path-dependent actions, placement also matches the root-path groups described below. An exact identity is never a placement property derived from a record, because placement properties are static per worker and cannot carry a digest per repository. The one exception is an evidence set that a root-path group declares in the repository's own `struo.star`. Components are placement properties so that most missing-component mismatches are never placed in the first place.

### The guard helper

The guard is `struo-toolchain-guard`, a helper that Struo ships for each execution platform. On macOS it is a universal binary that links only libSystem and is ad-hoc signed; on Linux it is a static musl binary. Each protocol version has one published, pinned artifact, and later Struo releases reuse that same binary. Its digest therefore changes only when the protocol changes, and a Struo release does not invalidate guarded cache entries. Every Struo release bundles the guard artifacts for all platforms, so a Linux client can upload the macOS guard. A guard bug is fixed with a new protocol version, which invalidates guarded entries once. That is accepted as rare. It is added to every guarded action as an input, together with a per-action manifest. Only the manifest's evidence part enters the action key. On Struo-managed executors, locate candidates and the path map reach the guard as execution properties, so a relocatable action keeps one key across executors. A remote execution backend digests every input, so there the locate part is in the backend's digest, and relocatable results are shared only within one executor configuration. The manifest lists every root, locate rule, evidence entry and `action_env` entry to check, across instances, components and `depends_on`. The guard runs no toolchain code and no shell. It wraps the action's command:

1. **Locate.** For each root, it reads the environment variable, then the candidate globs, and resolves each candidate's real path.
2. **Check.** It compares each candidate's evidence with the manifest and picks a match for every root. For a path-dependent action, the only candidate is the root path in the action's path map.
3. **Run.** It sets `TMPDIR` to a fresh scratch directory unless the action's `env` sets it, applies `action_env`, expands toolchain placeholders, and runs the command. The guard is the only place toolchain placeholders are expanded. Struo's existing marker resolver leaves them alone.
4. **Recheck.** After the command exits, it confirms that the evidence has not changed since step 2.
5. **Normalize.** For actions declared `relocatable = True`, it scans the outputs for every spelling it observed for each root that the action's placeholders or `action_env` reference, and for each ancestor below the candidate glob's fixed base directory, such as `/Applications`, which is excluded: the environment value, the candidate path and the real path. On a case-insensitive volume the scan ignores case. On a hit it fails with `toolchain_path_leak` and names the output. Outputs listed in `normalize_roots` have each root spelling rewritten to its placeholder instead. An ancestor spelling has no placeholder, so it always fails.

Hashing whole SDK trees on every action would cost too much, so each root is hashed once per supervisor and afterwards checked by its metadata. On a Struo-managed executor, the supervising process does this:

- The first action that needs a root hashes its evidence, single-flight, with every concurrent action waiting on the same computation. Around the hash it takes a metadata fingerprint of the same evidence: each node's device, inode, mode, size, modification time and inode change time, gathered with `lstat` and never reading contents. It keeps the digest only if the fingerprint is the same before and after hashing, and only if every time in it is older than a settle window of two seconds, so a write in the same timestamp tick cannot hide.
- Later actions pass the remembered pair to the guard as a verified hint. In steps 2 and 4 the guard takes the fingerprint again. When it is unchanged, the bytes are the ones that were hashed, because any write moves a file's inode change time and no process can set that time. Only when it differs does the guard hash the contents. Step 4 fails only if that new digest differs, so touching a file without changing it never fails an action.
- The guard reports every root it hashed with a stable fingerprint. The command could have written that report, so the supervisor does not adopt it: it forgets its remembered pair when the reported fingerprint differs and hashes the root itself before the next action. A forged report therefore costs one hash and never verifies anything.
- A fingerprint walk costs one `lstat` per evidence entry. For the iPhoneOS SDK, about 10,000 entries, that is tens of milliseconds per check on an Apple silicon Mac.
- Platforms without an inode change time have no fingerprint, and every check there hashes contents.
- Watching roots with the platform's file-change notifications (FSEvents on macOS, inotify on Linux) would make a check cost a constant per action. It is correct only if the supervisor can flush pending events before each check, which needs direct bindings to those APIs; a watcher that delivers events on its own thread can still be holding an edit when the check runs. It is left for a later local daemon or worker supervisor, where the metadata check stays the fallback for filesystems that cannot be watched.
- Digests are computed by the guard's implementation in both places, so the supervisor and the guard share one format. The tree digest format is versioned with the guard protocol. Symlinks are recorded by their target text and not followed. Only the executable bit of the mode is included, extended attributes are excluded, and names are compared as bytes.
- Digesting costs CPU and memory, so families declare resources for it through the normal resource declarations, and Struo admits that work like any other.

Verification results live in the supervisor's state, which action processes cannot write.

A remote execution backend has no supervisor that Struo controls, so the guard runs inside the action, without any state shared across actions. Until a backend provides its own read-only verification, Struo accepts guarded actions there only for families whose evidence is small enough to digest on every action. Xcode's evidence is not.

### Outcomes

**No candidate matches in step 2.** The guard writes a marker listing each candidate's evidence digest and exits with a reserved status. The marker is what counts, not the status: a command that happens to exit with the reserved status is still an action failure. On Struo-managed executors the supervisor writes the marker outside the action's writable tree. Struo classifies this as `toolchain_unavailable`, a placement failure. Nothing has run, so the action can be placed elsewhere with an unchanged key. The failure is never written to the action cache and never reported as a completed action.

**The recheck in step 4 fails.** The guard deletes the outputs and reports `toolchain_changed`. The command has already run once, so this is retried only for a duplicate-safe action. For any other action it is an action failure. When the command also exited non-zero, the recheck failure takes precedence, because the exit may come from the changed toolchain.

**Where the steps run.** Struo-managed executors run these steps outside the process they supervise, and they never upload outputs from an attempt the guard rejected. A remote execution backend runs the guard inside the action. There, deleting the outputs is what keeps them from being uploaded, so Struo accepts only backends that do not cache failed results. A release gate checks each backend.

The guard proves that the installation matches the evidence. It cannot defend against a malicious executor, which can fake any file it reads. The trust section covers what an executor may write.

Some host prerequisites have no files to digest, such as a first-launch setup that has not run. A family can declare readiness checks: files that must exist, or checked values that must equal a given value, such as Xcode's accepted license version. The guard checks them in step 2, and a failure is `toolchain_unavailable`. A prerequisite that neither evidence nor readiness checks cover fails as an action failure. Workers must be prepared so that it holds.

## Paths and placeholders

`toolchain_path(instance, root, path)` returns an opaque value. Analysis rejects any `path` that the evidence entries do not cover. Like `execution_path`, the value composes only into `argv`, `env`, and argument files that Struo writes. Concatenation, `in`, `%` and `len()` on it fail. Starlark's `str()` cannot fail, so it returns a description such as `toolchain_path("xcode-26", "developer_dir", "usr/bin/swiftc")`, which names no path and starts with no `/`; prelude code must branch on `is_toolchain_path(value)` before testing path strings. The value supports the operations path logic needs: equality, hashing and ordering, `parent()`, `join(relative)` with lexical normalization inside its root, and the predicate `is_toolchain_path(value)`. `toolchain_path_parts(value)` returns `(instance, root, path)` anywhere in analysis. `toolchain_arg(template, *values)`, as in `toolchain_arg("-fmodule-map-file={}", path)`, embeds opaque values in one argument, the way `execution_tool` bindings may appear inside `argv` and `env` values. Root-relative strings do not leak host paths, so they are safe to inspect. The action digest contains the placeholder. Argument files are digested with placeholders and expanded into a scratch copy, re-escaped for their declared format (one of the argument-file formats Struo already writes, versioned with the guard protocol), so a root containing spaces stays one argument. `write_path` contents cannot contain placeholders.

A placeholder is written `{{struo.toolchain:<instance>:<root>}}`, followed by the root-relative path. It uses the `{{struo.` prefix that Struo's execution markers already reserve, so no ordinary argument can contain it by accident.

Some family code builds arguments by string expansion rather than path logic. Xcode build settings are the example: `$(SDKROOT)/usr/lib` expands into a larger string, and a flag such as `-F$(PLATFORM_DIR)/Developer/Library/Frameworks` joins text before and after the path. `toolchain_text(value)` returns the placeholder text of a `toolchain_path` or `toolchain_arg` as a plain string, so such code can substitute it like any other value. `run_action` accepts placeholder text anywhere in `argv`, `env` and argument files and checks it the way it checks opaque values: each placeholder must name a root the action's requirements include, and the path after it, which ends at whitespace or one of `:;,="'(){}` and `#`, must stay inside its root and be covered by the evidence. A real path that contains one of those characters is checked only up to it. That checks an ancestor of the path, and an ancestor covered by the evidence covers everything below it, so the check is never looser. Host reads, host commands, host tree digests and `write_path` content reject placeholder text, because the path it names exists only on the host that runs the action. The guard already expands placeholders anywhere in an argument, so it needs no change.

Scanner output that `normalize_roots` rewrote reaches deferred planning as text. `json_decode` and `plist_decode` take a `toolchain_paths = True` option that turns placeholders back into opaque values for path logic such as `parent()`. A planner that skips the option still passes its strings through the same `run_action` checks.

`toolchain_path` generalizes `execution_tool`. The verified digest comes from the evidence instead of a host path, and the resolution comes from the guard instead of a resolve command.

### Keys for relocatable and path-dependent actions

A **relocatable** action (`relocatable = True`) uses a key built from execution identities alone. Step 5 enforces that its outputs do not embed a root, so a target kind that forgets a prefix map gets a failure, not a poisoned shared key. A tool that compresses or encodes paths can still hide them from the scan, so a target kind should mark an action relocatable only for tools it has checked.

A **path-dependent** action is the default. Its key also includes a root path for each root it uses, chosen before placement.

- An executor declares root-path groups in its infrastructure properties. Each group maps instance, platform and root to an absolute path, and the executor routes a group's actions only to workers installed that way. Each executor serves one platform today, so the `toolchain_roots` property names only instance and root.
- The client picks one declared path map for the roots the action uses, the same way every time: the executor's first declared group that has those roots, then the smallest map in sort order. The same action therefore gets the same key on every run. The client puts that map into the key and into placement, so the key is known before cache lookup, both on the client and on a remote backend.
- A pool where Xcode is installed at different paths is several groups. A path-dependent action runs, and caches, within one group. When every worker in its group is excluded, the client re-keys the action with the next group in the same order, and fails only when no group remains.
- The guard accepts only the path in the map, and reports `toolchain_unavailable` if the worker's install differs.
- An executor that declares no root-path groups can run only relocatable guarded actions, plus actions declared `cacheable = False`.

## Producing facts

`struo edit refresh-toolchain-facts [instance...] [--executor NAME]` builds each instance in three phases, for each variant platform:

1. **Probe.** Run the guard in locate mode on an executor whose placement properties match the selector, the platform, and every component the instance lists. It returns each candidate of each root, plus the text of the evidence files the family marks readable, such as version plists. A root located `within` another root has one candidate inside each candidate of that root. The family's `accepts(selector, candidates)` evaluates them on the client. It picks one candidate for each root that has its own locate rule, or explains why none fits, which is `toolchain_unavailable`. Roots inside an accepted root follow it. Only then does the guard hash evidence, and only for the accepted installation, so a host with ten Xcodes hashes one. The accepted evidence becomes the expected evidence for phase 2, and it is final: phase 2 cannot add entries.
2. **Produce.** Evaluate the producer. It receives the readable files of the accepted installation and returns the family's record fields; Struo adds the roots, evidence and `action_env`. A family whose facts need a tool's output, not only files, declares producer actions, each guarded against the accepted evidence and keyed by it. A retry on another worker succeeds only if that worker has the same bytes, so one record never mixes installations. A family declares them with an `actions(selector, installation)` function that returns `producer_action(argv, env, normalize)` values spelled with root placeholders, and the producer receives each action's standard output. The Xcode family needs only readable files and declares none.
3. **Commit.** Validate the record against the schema, the path rules, the evidence coverage and the size limits, then commit it with the protocol below.

Refresh skips phase 2 and changes nothing only when the whole committed state is valid: the record parses, every sidecar is present with a matching digest, the schema is current, the family, selector, platforms and components equal the instance, and phase 1's evidence equals the record's, or for a family with multiple sets, is already listed. For families without multiple sets, phase 1 prefers a worker whose evidence matches the committed record. It adopts different evidence only when no eligible worker matches, or when `--force` is given. Any other invalid state, such as a respelled selector or a missing sidecar, regenerates the record from the preferred worker. CI jobs that refresh on every pipeline therefore cannot flip the record between workers. `--force` also regenerates a record after a producer fix that did not bump the schema.

Producer actions must declare `network = "deny"`, no `local_state`, and `relocatable = True`, and the guard gives them scratch `TMPDIR` and `HOME`. A producer action that reports toolchain paths, such as `xcrun --show-sdk-path`, lists that output in `normalize_roots`. The producer then turns the decoded values into record fields with `toolchain_path_parts(value)`.

These declarations make an action duplicate-safe only on an executor that enforces them. Struo-managed executors do. From milestone 3, a remote backend can declare in its infrastructure properties that it enforces them. Struo cannot check that declaration, so the backend's operator is responsible for it. A family whose tool can only be identified through a network service cannot be guarded by file evidence. Its producer may declare `network = "allow"`, but its actions are never duplicate-safe and its guarded actions are never cacheable.

Producer results are cached in the producing executor's trust domain, under keys that include the accepted evidence. A cached result is therefore tied to evidence that phase 1 measured on a real worker in the same run. `--verify` and `struo query check-toolchain-facts` bypass every cache. They run phases 1 and 2 on two sources with different image identities, or on the local host and one worker. An image identity is a value the executor declares, and a bare-metal worker declares its machine and OS build. Verification is only as independent as those declarations, so `--verify` logs both identities for a reviewer. With only one eligible source they fail with `toolchain_facts_unverifiable` instead of checking a worker against itself. `check` writes nothing, and fails when its result differs from the committed file.

## Committing atomically

Each refresh holds an advisory OS lock (`flock` or its equivalent) on its own lock file under `.struo/locks/refresh/` for its whole lifetime. All temporary files live under `.struo/tmp/` and are named after that lock. The refresh commits each instance independently and reports which ones it committed:

1. Write the sidecars under `.struo/tmp/`, named by content digest, and fsync them.
2. Write the record to a temporary file and fsync it. If `.struo/` is on a different filesystem from the facts file, the refresh fails with `toolchain_facts_unwritable` before running anything. It does not fall back to writing temporary files into the source tree.
3. Take the advisory per-path lock for the facts file. Under it:
   - Open the facts file, read it through that descriptor, and keep its `fstat` identity.
   - Re-read `struo.star`. If the family, selector, platforms, components or schema changed since the refresh started, stop with `toolchain_facts_conflict`.
   - If the file already has the new digest and every sidecar it lists is present and valid, stop with success.
   - If its digest differs from the one read at the start, stop with `toolchain_facts_conflict` and report both digests.
4. Rename the sidecars into place. Each sidecar's name changes with its contents, so it never overwrites anything, and an existing file with the same name already has those contents. Compare the facts file's stat identity (device, inode, size, mtime and ctime) with the one from step 3. Then rename the temporary record into place, fsync the directory, and read the file back. If the contents differ from the new record, report `toolchain_facts_conflict`.
5. Still under the lock, delete the sidecars of this instance that the new record does not list. Also delete temporary files whose refresh lock is free, meaning their owner exited.

A killed refresh leaves the committed state either unchanged or fully replaced. It can leave behind files under `.struo/`, which a later refresh removes, and sidecars that were renamed into place but are not referenced, which the next commit removes. Git and editors do not take Struo's lock. A write from one of them that lands after step 4's stat check and before its rename is overwritten and not detected. The read-back detects a write that lands after the rename. The RFC accepts this window. It is normally short, though a refresh that is preempted or paused between the stat check and the rename widens it.

Rerunning a refresh is always safe. Two refreshes of the same toolchain produce byte-identical records, so an agent that retries after a lost response gets success, and two CI jobs refreshing the same instance cannot overwrite each other in a loop.

## Failure and retry

These rules apply to every input Struo produces remotely for analysis, not only to toolchain facts.

- **Graph loading reads committed files only.** It never waits on, retries, or contacts a remote machine.
- **A retry after an uncertain outcome requires duplicate safety.** An uncertain outcome is a lost response, a timeout after dispatch, or a failed recheck. The action is retried only if it is duplicate-safe on an executor that enforces its declarations, and only once the publication claim exists. Otherwise the action fails.
- **Failures are classified before any retry.** Transport errors, timeouts, termination by signal, and `toolchain_unavailable` are infrastructure failures. A non-zero exit after the guard accepted the worker is an action failure, and it is never retried. A record that fails validation is deterministic, and the refresh stops.
- **Rerouting excludes, it does not loop.** On executors that can choose workers, each invocation keeps an exclusion set keyed by worker and execution identity, and excluding a worker costs no budget. On a backend that cannot choose workers, guard rejections count against a per-action reroute limit, not the invocation budget. That limit makes failure unlikely but not impossible: with k reroutes and a fraction p of bad workers, about N·p^k of N actions still fail. Reroutes across the invocation are also capped by wall time, so a mostly bad pool ends the build instead of spinning. When no eligible executor remains, the invocation fails at once with one aggregated `toolchain_unavailable` diagnostic. It lists each observed evidence digest beside the expected one and suggests refreshing the facts or installing the toolchain.
- **Infrastructure retries share one budget.** One invocation-wide budget of attempts and wall time covers transport retries for producer actions and guarded actions. A per-worker circuit breaker stops new placements after repeated infrastructure failures. A flapping worker therefore costs a bounded amount, however many actions the build has.
- **Builds keep their snapshot.** A running build uses the facts it loaded.

## Trust

The facts file is reviewed like any other checked-in change. A refresh writes only to the local workspace. The record is never taken from a peer or a cache. Only producer action results are cached, and they are bound to evidence measured in the same run.

The guard catches honest misconfiguration: a wrong Xcode, a partial update, a missing component. It does not catch a malicious executor, which can fake any file the guard reads. Guarded build results go into an action cache, so cache writes are partitioned by trust domain, and a client reads only from domains it trusts. For now a trust domain is the cache partition that [executor hardening](0014-executor-hardening.md) already keeps: provider, adapter, environment, account and project. It is not the executor name, since that is only a label in one workspace's `struo.star`. The local host is its own domain. Results are never shared across domains. A broader definition, such as image digests or provider attestation, is the open question [resource domains](0014-executors-and-resource-domains.md) leaves for sharing results across executors. Records must not contain secrets, and producers receive no credentials.

## Resources and limits

Producer and guard work goes through normal resource admission. The guard streams files through bounded buffers when it digests or scans them. Refresh logs, through `tracing`, the instance, the schema, the accepted evidence digest, the executor, the worker, attempts, cache hits, exclusions and the outcome. It never logs record contents.

## Surfaces

Every MCP tool has a matching `struo query` or `struo edit` subcommand:

| CLI | MCP |
| --- | --- |
| `struo query toolchain-facts [instance]` | `struo_query_toolchain_facts` |
| `struo query check-toolchain-facts [instance]` | `struo_check_toolchain_facts` |
| `struo edit refresh-toolchain-facts [instance] [--force] [--add-set] [--prune-sets]` | `struo_refresh_toolchain_facts` |
| `struo edit toolchain <instance> ...` | `struo_edit_toolchain` |

- Refresh lives under `edit` because it writes checked-in files. It runs remote actions, as `struo query validate-actions` already does.
- `struo edit toolchain` adds and edits `[toolchains.*]` entries through `manifest_editor`. `target_validator` reports the diagnostics above in the shared shape.
- `struo toolchain inspect` lists instances.
- Families, with their selector schemas, components and readable schemas, are discoverable through `struo_list_target_kinds` and `struo_query_schema`.
- `struo query graph-repro` copies every instance's facts file and the sidecars it lists, as it copies `struo.star`, so a Linux reproduction of an Xcode graph loads.
- Starlark adds:
  - `toolchain_facts` and `toolchain_installed`
  - `toolchain_path`, `toolchain_path_parts`, `toolchain_arg` and `is_toolchain_path`
  - `requires_toolchain` with `toolchain_requirement`, and `relocatable` and `normalize_roots` on `run_action`
  - the `toolchain_paths` decoder option
  - a `toolchain_family(name, producer, schema, reads, roots, evidence, read, components, default_components, action_env, values, multiple_sets, readiness, placement, accepts, resources)` declaration, exported beside the target kind. Milestone 1 builds `name`, `producer`, `schema`, `roots`, `evidence`, `read`, `components`, `default_components`, `action_env` and `accepts`; until families are discoverable, readers pass older schemas to `toolchain_facts(reads = ...)`.

  The Starlark modules reference documents each one. Every family ships a starter example that loads without diagnostics from a committed facts file.
- The manifest reference adds `[toolchains.<name>]` to the root-only tables. The infrastructure reference documents the new executor properties: root-path groups, extra locate candidates, worker placement properties, image identity, and the duplicate-safety declaration.

## Applying it to Xcode

The family has two roots. `contents` is the application's `Contents` directory, located through `/Applications/*.app/Contents`. `developer_dir` lies `within` it as `Developer`, so both always come from one installation. `accepts` reads `version.plist` at each candidate, skips applications that are not Xcode, and picks the one whose version and build match `select`. Without a matching Xcode it lists the versions it found. The evidence covers:

- `contents`: `version.plist` and the `SharedFrameworks` tree.
- `developer_dir`: the default toolchain's `usr/bin` and `usr/lib` trees, which include `usr/lib/swift/host/plugins`. These hold `swift-frontend`, `swift-driver`, `swift-plugin-server`, `clang`, `ld`, `libtool`, `lipo`, `dsymutil` and `strip`.
- `developer_dir`: the `usr/bin` and `usr/lib` trees, which hold `xcrun`, `actool`, `ibtool`, `momc`, `mapc`, `xcstringstool` and `intentbuilderc` and the libraries they load.

Each SDK platform, such as `iphoneos`, is a component whose root is the platform directory `within` `developer_dir`, such as `Platforms/iPhoneOS.platform`. Its evidence is the platform's `Info.plist` and `version.plist` and the trees of its SDK, `Developer/Library` and `Developer/usr`, hashed once per supervisor and then checked by their metadata. An instance that lists no components gets `iphoneos`, `iphonesimulator` and `macosx`. The Metal toolchain and each simulator runtime are also components, with their own roots outside Xcode.

`codesign` and the OS build come from a separate `macos` instance, which the Xcode record does not list in `depends_on`. Ordinary Xcode actions therefore never depend on it. Signing actions name the `macos` instance in their own `toolchain_requirement`, with `/usr/bin/codesign` as its evidence. A `macos` variant may hold several accepted evidence sets, one per `codesign` build the team runs, and the key folds in the set the guard observes, so Macs on different patches re-key signing instead of failing. The system libraries the tools load live in the dyld shared cache, not as files, so file evidence cannot cover them. The OS build is a checked value instead: the `system` root is `/System/Library/CoreServices`, and the value is `ProductBuildVersion` in `SystemVersion.plist`. Actions whose output depends on it, such as resource compilers, name the `macos` instance with `identity = "values"`. Accepting a new patch build is a `struo.star` edit that lists it, or, for `codesign`, a refresh that adds an evidence set. `action_env` sets `DEVELOPER_DIR` and removes `TOOLCHAINS`, unless a dependent Swift toolchain instance sets it. The record holds the Xcode version and build, the default toolchain's path, and the Swift version, which the producer reads from the second line of a Swift interface the default toolchain ships, so Swift package tools versions need no `swiftc --version`. Each SDK component's record holds its root-relative SDK path, its SDK build, and the `SDKSettings.json` fields build settings derive from: the canonical name, version, display name, deployment targets, fallback names and the supported target of its own platform. Sidecars hold the SDK module graph.

`xcode.star` reads `toolchain_facts` when an instance exists, and otherwise keeps today's host probes. `apple_modules.star` replaces host tree digests in module identities with execution identities. Its scanner actions use `normalize_roots`, and its planner decodes with `toolchain_paths = True`, so planned module actions carry placeholders and share keys across install paths.

With an instance, the Apple target kinds resolve every Xcode tool, such as `swiftc`, `clang`, `libtool`, `actool`, `momc`, `ipatool` and `xcstringstool`, to a placeholder in `developer_dir` and require the instance with the SDK components the action reads. They run no `xcrun` during analysis, and a Mac without an instance keeps today's probes. Some behavior differs from the host-probed path:

- `codesign`, `osacompile`, `ruby` and `zip` run from their fixed system paths and require no instance until the `macos` family exists.
- Script phases whose environment holds expanded build settings require the instance. They drop `DEVELOPER_DIR` and `TOOLCHAINS`, which `action_env` sets.
- App thinning names the toolchain and `Platforms` directories relative to the developer directory, because the evidence covers each SDK and not those parent directories.
- Swift package manifest evaluation runs the instance's `swift` as a guarded action. Capturing the user's SwiftPM configuration reads host state, so the host does it: with `/usr/bin/python3` on macOS, and with Struo's own host reads elsewhere.
- A SwiftPM build-tool plugin does not see the toolchain's `bin` among its tool search directories, because its request is a written file, which cannot hold placeholders. It finds toolchain tools through the host `PATH`.
- Code coverage does not link the clang profile runtime, and Swift Testing does not add its library directory, because those paths need a host probe.

The resolver reads `project.pbxproj` with `plist_decode(format = "openstep")` and XCFramework `Info.plist` files as XML on every host, so neither needs `plutil`; only a binary property list does. The Xcode seed therefore lists only `xcrun`, which it uses without facts. With facts, an XCFramework's Swift imports come only from its textual interfaces, because finding the imports of a binary-only module means compiling against it; such a module contributes no dependency edges. With facts, intent definitions are not dry-run through `intentbuilderc`: the resolver derives the generated Swift files from the definition, one per intent whose type is not `System`, one per enum that sets `INEnumGeneratesHeader`, and one per custom type, and none when the definition uses manual code generation. This matched `intentbuilderc -dryRun` on every definition tried. Capturing the user's SwiftPM configuration on a host that is not macOS uses Struo's own host reads, under `~/.swiftpm` or `XDG_CONFIG_HOME` as SwiftPM does there, so it needs no host Swift. Package manifests are evaluated by a guarded action that runs the instance's `swift`, so a Linux load stops where a Mac load stops before that action has run, with `deferred_graph_incomplete`, and settling it needs a Mac executor.

## Rejected alternatives

**Dispatching probes during graph loading.** A query would block on a remote machine, fail with the network, and return a graph that depends on cache contents at that moment. Buck2 forbids side effects during analysis for these reasons, and Bazel's FAQ gives them for repository rules.

**A shared remote cache as the source of facts.** It cannot be reviewed, its entries can be evicted so offline loads stop working, and it needs a trust model for writers.

**A guard that is a toolchain command.** A guard built on `xcrun`, `plutil` or `xcodebuild -version` trusts the code it checks, and it misses changed binaries whose version files did not change. Buck2's checker reads plists through its own binary, but it checks only the version.

**Exact identity as a placement property.** Placement properties are static per worker, so a digest per repository would make actions unschedulable or split the cache on every producer change.

**The producer's code digest as the staleness signal.** Every Struo release that touched the producer would invalidate all committed records, and Linux clients would break until someone refreshed them on a Mac.

**Resolved roots in the key of a path-dependent action.** Only the guard knows those roots, after placement, so the client could not look the action up in the cache.

## Open questions

How should a trust domain be identified so guarded results can be shared across executors: by image digest, by provider attestation, or something else?

## Release gates

1. **Linux loads match Mac loads.** Load an Xcode project graph on Linux from committed facts. Compare `struo query targets` and target details with a Mac load of the same commit, including a Mac whose installed Xcode differs from the record. On that Mac, verify that building reports the three repairs and that a second local instance builds.
2. **Commits are atomic.**
   - Kill a refresh at every step, and verify the committed state, sidecars included, is either unchanged or fully replaced.
   - Race two refreshes; race a refresh against `git checkout` of the facts file; race a refresh against a retry of itself.
   - Refresh the same toolchain twice and verify the records are byte-identical.
3. **Retries stay bounded** (milestone 2).
   - Inject lost responses, timeouts and a flapping worker.
   - Add a worker with the wrong Xcode build and a worker missing the iOS platform, on an executor that can exclude workers and on one that cannot.
   - Verify that retries stay within their budgets, that no action failure and no uncertain non-duplicate-safe action is retried, and that the aggregated diagnostic appears when no worker qualifies.
4. **Keys behave as specified** (milestone 2, local parts in milestone 1).
   - Run relocatable actions on two workers whose Xcode is in different directories, and verify a shared cache hit.
   - Make one action embed its root through a symlinked `DEVELOPER_DIR`, and verify `toolchain_path_leak`.
   - Verify that a path-dependent action is looked up before placement and that it rejects a worker whose root differs from what its executor declared.
5. **The guard catches changes.**
   - Replace a tool binary, add a plugin, and replace a library in place, each while keeping `version.plist`.
   - Switch `xcode-select` between actions, and update Xcode during a long action.
   - Verify that the guard rejects each case and that nothing reaches the action cache.
6. **Guard overhead is measured.** Measure the cost per action with a cold verification and with a verified root checked by its metadata, for the largest evidence a family declares. From milestone 3, verify that each supported remote backend does not cache failed results.
