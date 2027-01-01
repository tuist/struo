use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ModuleAuthoringContract {
    pub language: &'static str,
    pub registration: &'static str,
    pub declaration_source: String,
    pub schema_invariants: Vec<&'static str>,
    pub native_project_contract: Vec<ContractEntry>,
    pub resolver_contract: Vec<ContractEntry>,
    pub context_fields: Vec<ContractEntry>,
    pub analysis_primitives: Vec<ContractEntry>,
    pub action_primitives: Vec<ContractEntry>,
    pub lint_contract: Vec<ContractEntry>,
    pub test_contract: Vec<ContractEntry>,
    pub maintenance_invariants: Vec<&'static str>,
    pub starter: &'static str,
    pub lint_starter: &'static str,
    pub lint_target_starter: &'static str,
    pub lint_adapter_starter: &'static str,
    pub normalized_lint_result_example: Value,
    pub test_starter: &'static str,
    pub test_target_starter: &'static str,
    pub normalized_test_result_example: Value,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ContractEntry {
    pub signature: &'static str,
    pub purpose: &'static str,
}

const LINT_STARTER: &str = r#"def _package_path(ctx, path):
    package = ctx["label"]["package"]
    if package:
        return package + "/" + path
    return path

def _scripted_lint_impl(ctx):
    lint_dir = ctx["build_dir"] + "/lint"
    report = lint_dir + "/report.sarif"
    results = lint_dir + "/lint_results.json"
    sources = glob(ctx["srcs"])
    config = glob(ctx["attr"].get("config") or [])
    data = glob(ctx["attr"].get("data") or [])
    program = _package_path(ctx, ctx["attr"]["program"])
    python = ctx["deps_by_role"]["python"][0]["executable"]
    argv = [
        execution_path(python["path"]),
        "-B",
        program,
        "--report", execution_path(report),
        "--analyzer", ctx["attr"]["analyzer"],
    ] + (ctx["attr"].get("args") or []) + sources
    findings_exit_code = ctx["attr"].get("findings_exit_code")
    if findings_exit_code == None:
        findings_exit_code = 1
    success_codes = [0]
    if findings_exit_code != 0:
        success_codes.append(findings_exit_code)
    inputs = sources + config + data + [program]

    if ctx["verb"] == "lint":
        run_action(
            argv = argv,
            inputs = inputs + [python["path"]] + python["runtime_files"],
            outputs = [report],
            clean_paths = [report],
            create_dirs = [lint_dir],
            success_exit_codes = success_codes,
            toolchain_identity = "scripted_lint.v2",
            identifier = "scripted_lint:" + ctx["label"]["id"],
        )

    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "scripted_lint",
        "affected_inputs": inputs,
        "lint_info": {
            "schema": "struo.lint_info.v1",
            "target": ctx["label"]["id"],
            "analyzer": {
                "type": ctx["attr"]["analyzer"],
                "display_name": ctx["attr"]["analyzer"],
                "metadata": {},
            },
            "command": {"argv": argv, "env": {}, "cwd": "."},
            "outputs": {
                "sarif": report,
                "results": results,
                "native_results": [],
                "logs": [],
            },
            "scope": {"requested": sources},
            "execution": {
                "cacheable": True,
                "run_from_workspace_root": True,
            },
            "metadata": {},
        },
    }

scripted_lint = target_kind(
    docs = "Runs a project-owned lint adapter and exposes normalized findings.",
    attrs = [
        attr("analyzer", "string", required = True, configurable = False),
        attr("program", "string", required = True, configurable = False),
        attr("config", "list<string>", default = "[]", configurable = False),
        attr("data", "list<string>", default = "[]", configurable = False),
        attr("args", "list<string>", default = "[]", configurable = False),
        attr("findings_exit_code", "int", default = "1", configurable = False),
    ],
    deps = [dep("python", ["struo_executable"], "Python that runs the adapter.", host = True)],
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    impl = _scripted_lint_impl,
)
"#;

const LINT_TARGET_STARTER: &str = r#"load("modules/lint.star", "scripted_lint")

modules(paths = ["modules/*.star"])

github_release(
    name = "python",
    repository = "astral-sh/python-build-standalone",
    assets = {"*": "cpython-3.14.*-install_only_stripped.tar.gz"},
)

scripted_lint(
    name = "lint",
    srcs = ["src/**/*.txt"],
    dependencies = {"python": ["python"]},
    analyzer = "TODO checker",
    program = "tools/lint_adapter.py",
    findings_exit_code = 1,
)
"#;

const LINT_ADAPTER_STARTER: &str = r#"import argparse
import json
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("--report", required=True)
parser.add_argument("--analyzer", required=True)
parser.add_argument("sources", nargs="*")
args = parser.parse_args()

findings = []
for source in args.sources:
    path = Path(source)
    for line_number, line in enumerate(path.read_text().splitlines(), start=1):
        if "TODO" not in line:
            continue
        findings.append({
            "ruleId": "todo",
            "level": "warning",
            "message": {"text": "Resolve this TODO before merging."},
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": {"uri": source},
                    "region": {"startLine": line_number, "startColumn": 1},
                },
            }],
        })

report = {
    "version": "2.1.0",
    "runs": [{
        "tool": {"driver": {"name": args.analyzer, "rules": []}},
        "results": findings,
    }],
}
Path(args.report).write_text(json.dumps(report, indent=2))
raise SystemExit(1 if findings else 0)
"#;

#[must_use]
pub fn module_authoring_contract() -> ModuleAuthoringContract {
    let common = crate::modules::common_module_source();
    let declaration_source = common
        .split_once("\ndef _ends_with")
        .map_or(common, |(public, _)| public)
        .trim()
        .to_string();
    ModuleAuthoringContract {
        language: "Starlark",
        registration: "modules(paths = [\"modules/*.star\"])\n",
        declaration_source,
        schema_invariants: vec![
            "Supported attribute types are string, bool, int, float, list<string>, map<string,string>, target, package_relative_path, and select values for configurable attributes.",
            "Read the built-in source field from ctx[\"srcs\"]. Do not declare srcs as a required attribute.",
            "Use package_relative_path for literal slash-separated paths inside the package. Absolute paths and dot segments are rejected before analysis.",
            "Set allowed_values on string or target attributes when validation must reject values outside a fixed set before analysis.",
            "Set disallowed_values on string or target attributes when validation must reject a small reserved set before analysis. Surrounding whitespace is ignored when comparing values.",
            "Set implemented = False only for discoverable compatibility attributes that validation must reject until the target kind gives them behavior.",
            "attr.default is optional schema documentation and must be a string; it does not insert a runtime value. Implementations must use ctx[\"attr\"].get(...) when an optional attribute needs a fallback.",
            "Set configurable = False when analysis or output identity cannot safely vary through select.",
            "Dependency declarations name provider records accepted from ctx[\"deps\"] and ctx[\"deps_by_role\"], and implementations should consume provider fields instead of dependency target kind names.",
            "Set dep.min_count and dep.max_count when validation must reject a dependency role with too few or too many targets before analysis.",
            "An implementation must return a JSON-shaped provider record whose fields satisfy the target kind's declared provider contract.",
            "Resolver-owned attributes and synthetic target attributes must be declared in their target kind schemas.",
            "Modules are trusted analysis code. Host commands must be deterministic, must not mutate workspace sources or the build output tree, and may keep resolver scratch state only under .struo/tmp. Fetching and build work belong in explicit workflows and actions.",
        ],
        native_project_contract: vec![
            entry(
                "native_project(target_kind, markers, name = None, target_name = None, docs = \"\", inputs = [], exclude = [], input_exclude = [], manifests = [], on_match = \"descend\", max_depth = 16, requires_tools = [], owns_descendants = False, workspace_markers = [], marker_exclude = [], enclosing_on_demand = False, members = [], claimed_by = [], owned_descendant_dirs = [], export_roots = [], primary_json_pointer = \"\", package_claimed_by = [])",
                "Declare how Struo recognizes native project roots and maps each match to one ordinary seed target.",
            ),
            entry(
                "owned_descendant_dirs",
                "Package-relative directories owned by a native project match. Other native project roots in those directories do not produce independent seeds. Files remain available as inputs. Defaults to an empty list.",
            ),
            entry(
                "markers",
                "Normalized package-relative files that must all exist before the native project matches. A path segment may hold one `*`, such as `*.native` or `project.*`, matching at least one character.",
            ),
            entry(
                "marker_exclude",
                "File name patterns, in the same one-`*` grammar, that the first marker never matches, such as `*.bak` copies beside `project.*` files.",
            ),
            entry(
                "primary_json_pointer",
                "Optional RFC 6901 pointer starting with `/`. The single-segment primary marker must be a regular JSON file at most 1 MiB and contain a non-null value at that pointer.",
            ),
            entry(
                "claimed_by",
                "Target kinds that already describe the project. A target of one of these kinds whose sources or resolver inputs cover the first marker suppresses the discovered seed. Same-package native seeds can make this claim regardless of discovery order.",
            ),
            entry(
                "package_claimed_by",
                "Authored target kinds that own the project in their exact package, regardless of marker coverage. These targets suppress only that package's discovered seed, never parent, child, or sibling packages. Defaults to an empty list.",
            ),
            entry(
                "target_name",
                "Seed target name. With a single-segment wildcard first marker and on_match = \"descend\", one `*` in the name stands for the text the wildcard matched, and each matching file seeds its own target, so `*_app` names the seed for `project.web` `web_app`.",
            ),
            entry(
                "target_kind",
                "Target kind used by the virtual or materialized seed. Put native metadata interpretation in this target kind's resolver.",
            ),
            entry(
                "inputs",
                "Optional package-relative text globs added to the seed's resolver inputs. Marker files are always included.",
            ),
            entry(
                "exclude",
                "Directory names skipped while discovering native project roots.",
            ),
            entry(
                "input_exclude",
                "Directory names that cannot hold a resolver input, skipped while gathering them. Separate from exclude: a vendored dependency directory is not a project of its own, yet its manifest is an input to the project that vendored it, while a build output tree or a version control directory is neither.",
            ),
            entry(
                "manifests",
                "Package-relative globs for files that describe the project's structure rather than its implementation, such as package manifests and lockfiles. Defaults to the markers. struo query graph-repro copies these files and writes every other project file empty, so a graph loading problem reproduces without source code.",
            ),
            entry(
                "export_roots",
                "Literal package-relative directories additionally included in graph-repro, even when an ancestor is excluded by input_exclude. Defaults to an empty list. The same manifests classify copied files, other files become empty placeholders, nested input_exclude directories remain pruned, and symbolic links are not followed. Does not change native discovery or resolver inputs.",
            ),
            entry(
                "explicit target precedence",
                "An authored target suppresses a discovered seed in the same package. A resolver target also suppresses nested matches covered by its declared sources or resolver inputs. Loading fails with tool_hides_project when only the name of a pinned tool, a kind with lock_per_target that provides struo_executable, would hide a seed.",
            ),
        ],
        resolver_contract: vec![
            entry(
                "resolver(ctx)",
                "Import an authoritative locked dependency graph before validation and scheduling.",
            ),
            entry(
                "target_kind(resolver_metadata_only = True)",
                "Run an attrs-only resolver without reading srcs or resolver_inputs into ctx.files. It cannot add graph edges or targets and does not claim nested native projects. Deferred and fallback producers must supply its resolved attributes themselves; their concrete outputs do not run load-time callbacks.",
            ),
            entry(
                "target_kind(lock = \"ecosystem\")",
                "Let struo lock pin this project. When struo_lock_request(ctx) is not None, return or promise one lock_proposal target as a root; its files become struo.lock/<ecosystem>/<package>/. With lock_per_target = True each target owns one file there, named after it, so several targets can share a package. While building, use only the pins struo_lock_read returns and call struo_lock_stale when they do not satisfy the manifests.",
            ),
            entry(
                "ctx[\"files\"]",
                "Files selected by non-empty resolver_inputs, or srcs when resolver_inputs is empty or omitted, decoded as text and keyed relative to the owner package.",
            ),
            entry(
                "ctx[\"execution\"]",
                "Selected execution binding dictionary or None, matching execution_context() during the resolver callback.",
            ),
            entry(
                "ctx[\"event\"]",
                "The event document given to struo run --event, or None for every other command.",
            ),
            entry(
                "[{name, kind, deps, dependencies, srcs, visibility, attrs}]",
                "Compact resolver return form containing synthetic targets.",
            ),
            entry(
                "{targets, fallback_targets, roots, attrs, dependents}",
                "Detailed resolver return form with owner dependency roots and typed owner metadata. Resolver attributes cannot replace values declared by the owner target.",
            ),
            entry(
                "dependents: [{attr, kinds, targets}]",
                "Optional redirects for targets that depend on the owner. A dependent whose attribute `attr` is a key of `targets` depends on that emitted target instead. `kinds` limits an entry to target kinds; the first match wins, and other dependents keep the owner.",
            ),
            entry(
                "fallback_targets",
                "Optional leaf target records without dependency edges or resolver kinds. They are not implicit owner roots and fill otherwise unused IDs after ordinary resolution, in resolution order and within the workspace target limit.",
            ),
        ],
        context_fields: vec![
            entry("ctx[\"label\"]", "Package, name, and stable target id."),
            entry("ctx[\"attr\"]", "Typed target attributes."),
            entry("ctx[\"srcs\"]", "Declared source patterns."),
            entry(
                "ctx[\"deps\"]",
                "Provider records returned by dependencies.",
            ),
            entry(
                "ctx[\"deps_by_role\"]",
                "Provider records grouped by target-kind-defined dependency role, including deps.",
            ),
            entry(
                "ctx[\"build_dir\"]",
                "Workspace-relative durable output directory.",
            ),
            entry(
                "ctx[\"scratch_dir\"]",
                "Workspace-relative action-private directory.",
            ),
            entry("ctx[\"verb\"]", "Verb being analyzed."),
            entry(
                "ctx[\"execution\"]",
                "Selected execution binding dictionary or None, also present in deferred action planners. Matches execution_context(); it does not change the coordinator host platform.",
            ),
            entry(
                "ctx[\"configuration\"]",
                "Target operating system, architecture, and ordered select tokens configured by the workspace.",
            ),
            entry(
                "ctx[\"run\"][\"visible\"]",
                "Whether a visible runtime was requested.",
            ),
            entry(
                "ctx[\"run\"][\"args\"]",
                "Arguments supplied after `--` for the active run request. Interpretation is target-kind-specific. The list is empty for other verbs.",
            ),
            entry(
                "ctx[\"test\"][\"filters\"]",
                "Stable semantic test-unit identifiers requested for this test execution.",
            ),
            entry(
                "ctx[\"test\"][\"batch_id\"]",
                "Stable batch identifier for isolating outputs during parallel test execution, or None for a whole-target execution.",
            ),
        ],
        analysis_primitives: vec![
            entry(
                "execution_context()",
                "Selected execution binding dictionary or None outside analysis or without a binding. Contains provider and optional executor, environment, account, project, and generic properties. Properties are target-kind-owned JSON data and participate in analysis and action identity. Available during deferred action expansion; host_os() and host_arch() still describe the coordinator.",
            ),
            entry(
                "glob(patterns, exclude = [], *, ignore_files = [], ignore_symlinks = False)",
                "Expand package source patterns into sorted workspace paths, omitting matches selected by package-relative exclude patterns and, with ignore_files such as [\".gitignore\"], matches those files exclude by Git's rules.",
            ),
            entry(
                "walk_files(root, excluded_paths = [], excluded_names = [], include_empty_directories = False)",
                "Walk a package-relative directory into sorted workspace file and symbolic-link paths while pruning exact root-relative paths and names.",
            ),
            entry(
                "walk_symlinks(root, excluded_paths = [], excluded_names = [])",
                "Walk a package-relative directory and return one `path<NUL>target` string per symbolic link, without following links.",
            ),
            entry("execution_platform()", "Operating system and architecture of the machine that runs commands, as {\"os\": \"linux\", \"arch\": \"x86_64\"} in the spelling of host_os() and host_arch(). Differs from the host when an infrastructure provider runs them. None outside analysis, or when the provider's platform is unknown; the project then declares it with OSFamily and Arch in the platform execution property."),
            entry("host_arch()", "Read the normalized host architecture."),
            entry("host_os()", "Read the normalized host operating system."),
            entry("host_env(name, preserve_absence = False)", "Read one UTF-8 host environment variable. Preserve absence as None when requested; otherwise unset returns an empty string. Non-UTF-8 values fail."),
            entry(
                "host_env_snapshot(name, include_value = False)",
                "Capture one named raw environment state as an absent marker or SHA-256 digest, with optional UTF-8 value from the same read. Retain only name and state for replay and source-publication guards; this does not certify native configuration discovery or arbitrary executable inputs.",
            ),
            entry(
                "host_environment_sha256()",
                "Record a digest of the complete inherited host environment without storing its names or values. Use before discovery commands whose results depend on arbitrary environment variables; any environment change invalidates reuse.",
            ),
            entry(
                "analysis_warning(message)",
                "Emit a user-facing warning to standard error during analysis without failing the target. Warnings do not appear in graph validation diagnostics or replay when a graph is reused.",
            ),
            entry("workspace_root()", "Read the absolute workspace root."),
            entry("host_which(name)", "Resolve a required executable."),
            entry(
                "execution_tool(path, resolve, suffix = \"\")",
                "Bind an analysis executable to a prepared worker. The direct resolver argv returns an absolute path, optionally joined with suffix. Prepared execution verifies SHA-256 against the analysis executable; local and unprepared actions keep path. Use in argv and env, not generated file contents.",
            ),
            entry(
                "host_which_optional(name)",
                "Resolve an optional executable.",
            ),
            entry(
                "host_command(argv, env = {}, cwd = None, merge_stderr = False, check = True)",
                "Run a trusted discovery command whose arguments, environment, and working directory participate in analysis caching. It may write scratch state only under .struo/tmp. With check = False a non-zero exit returns the captured output instead of failing, for idempotent setup that a later probe verifies.",
            ),
            entry(
                "host_cached_command(argv, inputs, env = {}, cwd = None, check = True)",
                "Persist successful bounded discovery output against complete absolute file inputs, executable contents, effective working directory, explicit environment and a digest of inherited environment. Use a recorded walk to invalidate additions and removals. Do not use for commands with side effects or undeclared inputs. With check = False, non-zero exits return stdout without persisting it and make the analysis ineligible for graph replay, so temporary failures are retried.",
            ),
            entry(
                "host_git_checkout(url, revision, path, cache_root)",
                "Acquire a full hexadecimal Git commit using a locked shared bare repository at an absolute cache root and a workspace-local absolute checkout. Initial acquisition uses a full mirror; missing commits try shallow then ordinary fetch. Preserve origin and destination identity, retain selected commits, publish initial state atomically, reject URL mismatches and record detached HEAD. Shared repository objects must remain available while checkouts use them. Returns None.",
            ),
            entry(
                "host_git_checkouts(repositories, cache_root)",
                "Acquire a list of {url, revision, path} records with the same contract as host_git_checkout. Destinations must be distinct and non-overlapping. Each acquisition reserves default CPU and memory resources from the shared command pool; CLI memory-limit and cpu-limit apply. Independent repositories run concurrently; shared repositories retain their locks. Join all workers before returning, report the first error in input order, and record every HEAD on success. Returns None.",
            ),
            entry("host_file_exists(path)", "Test whether a host file exists."),
            entry(
                "host_directory_exists(path, no_follow = False)",
                "Test whether a host path is a directory and record the result for replay validation. With no_follow = True, a symbolic link at the final path component does not count as a directory.",
            ),
            entry(
                "host_path_exists(path)",
                "Test whether a host file or directory exists.",
            ),
            entry(
                "host_path_canonicalize(path)",
                "Resolve an existing absolute host path through symbolic links using filesystem path semantics. Return UTF-8 canonical spelling and record it for replay validation.",
            ),
            entry(
                "host_path_is_within(path, root)",
                "Test canonical host-path containment, resolving symbolic links.",
            ),
            entry(
                "host_file_read(path, capture_errors = False, optional = False, max_bytes = None)",
                "Read a host text file during analysis. max_bytes lowers the default read bound before allocation; optional captured failures return no value.",
            ),
            entry(
                "host_file_cms_content(path)",
                "Read the encapsulated UTF-8 content of a host CMS SignedData file without verifying its signature.",
            ),
            entry(
                "host_file_sha256(path)",
                "Digest a host file used during analysis.",
            ),
            entry(
                "host_symlink_target(path)",
                "Read where a host symbolic link points, or an empty string when the path is not a link.",
            ),
            entry(
                "host_file_size(path)",
                "Read the size in bytes of a host file, for deferred planners that describe produced artifacts.",
            ),
            entry(
                "host_tree_sha256(path)",
                "Digest an absolute host directory, including file contents and tree structure. Reuses metadata-validated digests and records the tree as an analysis observation.",
            ),
            entry(
                "content_sha256(text)",
                "Digest text deterministically without reading the filesystem.",
            ),
            entry(
                "host_file_contains(path, needle)",
                "Search a host text file.",
            ),
            entry(
                "host_read_dir(path, exclude = [], max_entries = None)",
                "List sorted names in a host directory. A bounded call returns entries and complete; a truncated listing cannot be reused from an analysis receipt.",
            ),
            entry(
                "walk_workspace_files(root, excluded_paths = [], excluded_names = [])",
                "Walk one workspace-relative directory without following symbolic links.",
            ),
            entry(
                "json_decode(source, *, toolchain_paths = False)",
                "Decode structured JSON data for a resolver. toolchain_paths = True turns strings that start with a toolchain placeholder into toolchain_path values.",
            ),
            entry(
                "json_encode(value)",
                "Encode Starlark scalars, lists, and string-keyed dicts into compact deterministic JSON with sorted object keys.",
            ),
            entry(
                "toml_decode(source)",
                "Decode structured TOML data for a resolver.",
            ),
            entry(
                "percent_decode(text)",
                "Decode percent escapes as UTF-8, preserving literal plus signs and malformed escapes; invalid decoded UTF-8 fails.",
            ),
            entry(
                "unicode_normalize(text, form = \"NFC\")",
                "Normalize text with NFC, NFD, NFKC, or NFKD; unknown forms fail.",
            ),
            entry(
                "content_digest(text, algorithm)",
                "Hash the exact UTF-8 bytes as lowercase hex using sha1, sha256, sha384, sha512, or blake3; unknown algorithms fail.",
            ),
            entry(
                "yaml_decode(source)",
                "Decode JSON-compatible YAML data for a resolver without including source text in errors.",
            ),
            entry(
                "plist_decode(source, *, format = \"xml\", toolchain_paths = False)",
                "Decode an XML property list, or with format = \"openstep\" an old-style ASCII one whose scalars are all strings, for a resolver. toolchain_paths = True turns strings that start with a toolchain placeholder into toolchain_path values.",
            ),
            entry(
                "plist_encode(value)",
                "Encode string-keyed dictionaries, lists, tuples, strings, integers, floats, and booleans as an XML property list; other values fail.",
            ),
        ],
        action_primitives: vec![
            entry(
                "declare_output(name)",
                "Reserve a durable target output path.",
            ),
            entry(
                "_action_source_files(paths)",
                "Return a workspace-source presentation descriptor for source_files, not a list for execution. When collecting action metadata, Struo memoizes existing file selection and repository-relative mapping outside execution observations. Exclude generated .struo paths, host paths, directories, and nonportable repository prefixes. Honor GIT_WORK_TREE when explicitly configured. Without a Git checkout or worktree, retain workspace-relative paths. Entries must be strings.",
            ),
            entry(
                "presentation = {package: {ecosystem, name, version, revision, digest, origin}, platforms: [{scheme, id, label, usage}], context: [{key, value, label}]}",
                "Optional bounded cosmetic data, not identity or cache inputs. All fields default; omit irrelevant concepts. Stable IDs and context values are separate from labels; usage is product or build-tool, never execution placement. No raw environment, credentials, host paths or authenticated URLs. Invalid optional metadata is omitted. At most eight platforms and contexts, 2048 bytes of string data; oversized IDs are dropped, never truncated. Deferred actions inherit platforms and context, not package ownership. Helpers _action_metadata, _action_package, _action_platform, and _action_context construct these records.",
            ),
            entry(
                "action_history_key(namespace, components)",
                "Return a producer-owned cross-run history descriptor for run_action(history = ...), never an execution/cache identity. Namespaces are ASCII tokens of 1–64 bytes with a derivation version. Hash 1–8 canonical JSON string components with SHA-256; at most 2048 component bytes and no controls. Include stable logical owner, native step and structural output variant, never run IDs, indices, cache digests, private paths, credentials or content revisions. Invalid keys become absent. Deferred children do not inherit keys; cached outcomes retain them. Legacy actions remain ungrouped. Bump the namespace when changing derivation.",
            ),
            entry(
                "declared_targets(package)",
                "Return the targets struo.star declares in a workspace-relative directory, before any resolver runs. Each is a dict with name, kind, the fields the author set, and attrs. Only a resolver or an implementation can call it.",
            ),
            entry(
                "toolchain_facts(family, *, schema, reads = [], instance = None)",
                "Return the committed facts record of the root toolchain(...) instance of family the target uses, or None when none is declared. Reads files only and never runs the toolchain. The record must match the instance's family, select, platforms and components, its digest and the schema or one of reads; sidecars are verified and returned under sidecars. Mismatches fail with toolchain_facts_stale naming the refresh command; newer formats fail with toolchain_facts_unsupported.",
            ),
            entry(
                "toolchain_path(instance, root, path)",
                "Return an opaque path inside root `root` of toolchain instance `instance`, where `path` is root-relative and must be covered by the evidence of the instance's committed facts record. It supports equality, ordering, hashing, parent() and join(relative), which stay inside the root, and goes into run_action argv and env. String operations fail. Only the toolchain guard on the executing host resolves it.",
            ),
            entry(
                "is_toolchain_path(value)",
                "Return whether value is a toolchain_path.",
            ),
            entry(
                "toolchain_path_parts(value)",
                "Return (instance, root, path) of a toolchain_path; path is root-relative and never names where the toolchain is installed.",
            ),
            entry(
                "toolchain_family(name, schema, roots, evidence, producer, components = {}, default_components = [], read = {}, action_env = {}, accepts = None, actions = None, docs = \"\")",
                "Declare a toolchain family. Refresh locates each root (absolute candidate globs, or a fixed path within another root of the same installation), reads the listed files at every candidate, lets accepts(selector, candidates) pick one installation, hashes only its evidence, runs the producer actions actions(selector, installation) declares, and assembles the record around what producer(selector, installation) returns from the files and the actions' outputs.",
            ),
            entry(
                "producer_action(argv, env = {}, normalize = False)",
                "Declare a command a toolchain family's actions function runs on the accepted installation. Spell roots with the placeholders in installation[\"paths\"]. It runs under the toolchain guard against the accepted evidence with no inputs, the network denied and a scratch HOME and TMPDIR, is cached under that evidence, and its standard output reaches the producer under installation[\"outputs\"]. normalize = True rewrites root spellings in the output to placeholders.",
            ),
            entry(
                "toolchain_text(value)",
                "Return the placeholder text of a toolchain_path or toolchain_arg, for code that builds arguments by string expansion. run_action accepts the text in argv, env and argument files when the action requires the instance, and checks every path in it, up to whitespace or one of :;,=#\"'(){}, against the evidence. Host reads, host commands and write_path content reject it.",
            ),
            entry(
                "toolchain_arg(template, *paths)",
                "Return one argument with each {} in template replaced by a toolchain_path, such as toolchain_arg(\"--include={}\", headers).",
            ),
            entry(
                "toolchain_requirement(instance, platform, components, *, identity = \"evidence\")",
                "Return a requirement for run_action(requires_toolchain = [...]): the action runs on platform against instance using components ([] for none). Its execution identity, from the record's evidence digests, action_env and depends_on instances, enters the action key; the record's other fields do not. identity = \"values\" also keys on checked selector values.",
            ),
            entry(
                "local_execution_state_enabled(*, optional = False)",
                "Return whether this build may keep managed workspace-local execution state. False by default, and always false for remote execution and sandboxes. With optional = True it is also true on Linux and macOS outside CI unless struo.star turns state off; use it for commands that pass local_args, which Struo can also run without the state. Gate stateful declarations on this capability and declare the ordinary command otherwise.",
            ),
            entry(
                "local_execution_state(namespace, key, compatibility, estimated_growth_bytes, *, compatibility_inputs = [], intact_exit_codes = [])",
                "Return a dict with path, compatibility, estimated_growth_bytes and optional compatibility_inputs for run_action(local_state = ...). Use a versioned ASCII namespace (1–128 letters, digits, dots, hyphens or underscores) and JSON-serializable structural key. The family path hashes namespace, key and active build directory, not compatibility. Compatibility hashes compiler configuration, command shape, explicit environment and dependency identities/paths, not source or dependency artifact contents. Each encoded identity is bounded to 64 KiB. Optional compatibility_inputs names declared action inputs whose exact execution-time digests join compatibility, for generated configuration records, not sources or normal dependency artifacts; at most 1024 paths and 64 KiB of path text. Growth must be a positive integer. One action owns a family; state must not overlap inputs, outputs, response files, redirected streams or cleanup/setup paths. Mutable state is local-only, not an output or shared CAS artifact. intact_exit_codes lists exit codes that leave the state usable when the run gives no usable result: the command failed, or for 0, an input changed while it ran. Any other such run resets it. Pass the arguments that use the state as run_action(local_args = [...]) when argv alone builds equivalent outputs: Struo reuses a shared result of argv first and adds local_args only to compile here. Stateful results and actions that read them stay workspace-local; other actions remain shareable. Deferred children declare their own descriptors.",
            ),
            entry(
                "action presentation",
                "All executable action primitives accept keyword-only display_name and source_files. These are presentation metadata, not cache inputs or action identity. Source files are repository-relative paths using forward slashes, without absolute paths, dot segments, empty segments, backslashes, drive prefixes, or control characters. Omission preserves legacy behavior; portable file primitives provide readable default names. Keep names free of secrets; control characters are normalized to spaces. Bundled kinds select existing workspace source files through the shared _action_source_files helper, excluding generated .struo paths and host files. Source links may be reduced and oversized names omitted to fit server event-size limits without dropping the action outcome.",
            ),
            entry(
                "execution_env(name)",
                "Return the PATH or HOME of whoever runs the command, resolved immediately before process launch so its value stays out of the action key.",
            ),
            entry(
                "execution_path(path)",
                "Resolve a workspace-relative path against the local, sandbox, or remote execution root immediately before process launch.",
            ),
            entry(
                "portable_tool_path(path)",
                "Spell the home directory and Struo's data and cache directories in a tool path or search path with markers that resolve immediately before process launch, so action keys match between users. Use the result in argv, env and toolchain_identity only, and only when the key identifies the tool in another way, such as its version or SHA-256.",
            ),
            entry(
                "write_path(path, content, *, display_name = None, source_files = [], presentation = None)",
                "Declare a portable file-writing action.",
            ),
            entry(
                "expand_actions(implementation, inputs, outputs, args, *, presentation = None)",
                "After prior actions finish, materialize inputs and invoke an exported Starlark planner with ctx.args, ctx.inputs, ctx.outputs, ctx.build_dir and ctx.label. The planner declares actions producing every promised output and returns None or a structured diagnostic. Recursive expansion is rejected.",
            ),
            entry(
                "copy_path(source, destination, kind = \"file\", inputs = [], toolchain_identity = None, identifier = None, cacheable = True, *, display_name = None, source_files = [], presentation = None)",
                "Copy one workspace path by value, automatically hashing each source, materializing a directory symlink at the destination, or merge directory contents while preserving their symlink layout.",
            ),
            entry(
                "materialize_host_file(source, destination, *, display_name = None, source_files = [], presentation = None)",
                "Snapshot a content-verified absolute host toolchain file into a workspace output.",
            ),
            entry(
                "materialize_host_tree(source, destination, *, display_name = None, source_files = [], presentation = None)",
                "Snapshot a content-verified absolute host directory into one workspace directory output while preserving file modes and symbolic links.",
            ),
            entry(
                "link_path(source, destination, identifier = None, *, display_name = None, source_files = [], presentation = None)",
                "Declare an uncached relative workspace link from an automatically hashed source without copying or caching the linked contents.",
            ),
            entry(
                "prepare_path(path, kind, identifier = None, *, display_name = None, source_files = [], presentation = None)",
                "Declare uncached path removal or directory creation when standalone preparation is required.",
            ),
            entry(
                "write_tree_digest(root, output, include_suffixes = [], inputs = [], identifier = None, cacheable = True, *, display_name = None, source_files = [], presentation = None)",
                "Declare a deterministic workspace tree digest action that automatically hashes its root.",
            ),
            entry(
                "merge_test_coverage(target, inventory, results, output, *, partial = False)",
                "Merge freshly measured single-unit normalized results against a current inventory, preserving instrumented zero-hit files and attributing positive hits only to their exact units. The bounded merge is uncached and preserves failed execution verdicts.",
            ),
            entry(
                "write_archive(entries, output, sha256_output = None, format = \"tar\", inputs = [], identifier = None, cacheable = True, uncompressed_sha256_output = None, *, display_name = None, source_files = [], presentation = None)",
                "Declare a deterministic archive from explicit file, directory, tree, and symlink entries with fixed metadata. Format tar.gz compresses with a fixed gzip header; sha256_output then digests the compressed bytes and uncompressed_sha256_output the tar.",
            ),
            entry(
                "download(*, urls, destination, integrity, extract = None, strip_components = 0, executables = [], request_headers = {}, authorization_env = None, identifier = None, display_name = None, source_files = [], presentation = None)",
                "Fetch content pinned by integrity from the first of an ordered list of http(s) or file:// mirrors, keeping it as a file or expanding a zip, tar, tar.gz, tar.xz, tar.zst, nar.xz, or nar archive into a directory output. executables marks files below the destination executable; without extract its one entry names the file inside the destination directory. authorization_env names a variable with the whole Authorization header, or `Bearer NAME` for one with only the credential. With nar, integrity pins the uncompressed archive, so mirrors can serve it as xz, zstd, or uncompressed. NAR requires a directory root and does not support stripping components. The cache key is the pin, extraction, executables, and destination, never the URLs, headers, or credentials.",
            ),
            entry(
                "extract_archive(*, source, destination, format, strip_components = 0, identifier = None, display_name = None, source_files = [], presentation = None)",
                "Extract a regular workspace file as zip, tar, tar.gz, tar.xz, tar.zst, nar.xz, or nar into a cacheable directory output. The source is automatically hashed and may be generated by an earlier action. Source symlinks and overlapping destinations are rejected. Extraction shares the bounded archive and staging policy with download.",
            ),
            entry(
                "download_and_extract(url, sha256, destination, authorization_env = None, identifier = None, cacheable = True, *, display_name = None, source_files = [], presentation = None)",
                "Download a checksum-pinned ZIP archive into a cacheable directory output. Authentication, when needed, is read from the named environment variable only while the action executes.",
            ),
            entry(
                "cmd_args(args, use_arg_file = None)",
                "Build a structured argument list, optionally backed by an argument file.",
            ),
            entry(
                "run_action(argv, inputs = [], outputs = [], clean_paths = [], create_dirs = [], cwd = None, env = {}, toolchain_identity = None, identifier = None, cacheable = True, inherit_parent_env = False, depends_on_prior_actions = True, stdout = None, stderr = None, sandbox = None, network = None, success_exit_codes = [0], *, display_name = None, source_files = [], presentation = None, history = None, resources = None, local_state = None, requires_toolchain = [], relocatable = False, normalize_roots = [], rewritten_inputs = [])",
                "Declare a direct executable invocation with explicit inputs, outputs, setup, caching, sandbox policy, and exit codes that indicate valid outputs. Optional resources is a dictionary containing only cpu_slots (positive integer, default 1), memory_bytes (nonnegative integer, default 0 for the pool's undeclared estimate, normally 250 MiB), and slots (string-to-nonnegative-integer dictionary; zero removes a slot). Estimates are clamped to available pool capacity, not guaranteed minimums. Unknown keys and invalid values fail analysis. `inherit_parent_env` requires `sandbox = \"off\"` and cannot use `network = \"deny\"` or `\"bind-only\"`. Explicit `env` values take precedence. Cacheable actions include the effective environment in the cache key. Use `struo query validate-actions` to investigate filesystem contract drift without changing the sandbox policy. requires_toolchain lists toolchain_requirement values; argv and env may then contain toolchain_path and toolchain_arg values naming roots of those instances, and the toolchain's action_env variables cannot be set in env. relocatable = True asserts the outputs embed no toolchain root; normalize_roots names declared outputs whose root spellings are rewritten to placeholders. rewritten_inputs names entries of inputs that the command itself changes, so changing them does not keep the result out of the cache.",
            ),
        ],
        lint_contract: vec![
            entry(
                "providers = [\"struo_lint_info\"]",
                "Declare the reserved provider whenever a target returns a `lint_info` record for generic lint execution.",
            ),
            entry(
                "verb(\"lint\", [\"default\", \"lint_results\"])",
                "Expose the generic lint verb and its conventional output group.",
            ),
            entry(
                "provider[\"lint_info\"]",
                "Return outputs.sarif and outputs.results. scope.requested lists the checked files, which Struo needs to correct absolute paths in a cached report. schema, target, analyzer, command, execution, and metadata are optional.",
            ),
            entry(
                "run_action(..., success_exit_codes = [0, findings_code])",
                "Treat a documented findings exit code as valid completion so the analyzer report is captured and cached. Unexpected codes remain failures.",
            ),
            entry(
                "lint_info.outputs.sarif",
                "Name the declared Static Analysis Results Interchange Format report produced by the target actions.",
            ),
            entry(
                "lint_info.outputs.results",
                "Reserve the normalized `struo.lint_results.v1` destination written by `struo lint` after it reads the portable report.",
            ),
            entry(
                "lint_info.outputs.native_results",
                "List native analyzer reports retained for inspection when a second declared action converts them to the portable report.",
            ),
        ],
        test_contract: vec![
            entry(
                "providers = [\"struo_test_info\"]",
                "Declare the reserved provider whenever a target returns a `test_info` record for the generic test discovery and execution surfaces.",
            ),
            entry(
                "verb(\"test\", [\"default\", \"test_results\", \"logs\"])",
                "Expose the generic test verb and its conventional output groups.",
            ),
            entry(
                "provider[\"test_info\"]",
                "Return `schema`, `target`, `runner`, `command`, `outputs`, `listing`, `filtering`, `sharding`, `retries`, `execution`, `labels`, and `metadata`. The test starter shows the complete required shape.",
            ),
            entry(
                "provider[\"test_discovery_inputs\"]",
                "Optionally list the workspace files whose contents can change discovered test identities. Struo fingerprints them before reusing a manifest.",
            ),
            entry(
                "provider[\"portable_test_configuration\"]",
                "Optionally return resolved discovery configuration, environment, and semantic tool identities without installation paths. Use `_portable_test_configuration(ctx, tool_attributes, tool_identity, env)` to retain all non-tool attributes. Keep workspace runner programs and dependencies in declared inputs. Portable replay otherwise binds complete metadata conservatively.",
            ),
            entry(
                "ctx[\"build_dir\"] + \"/test[/batches/<batch_id>]/test_results.json\"",
                "Write normalized results under a batch-isolated directory when batch_id is present. The record uses schema `struo.test_results.v1` and contains target, runner, status, summary, cases, and artifacts.",
            ),
            entry(
                "case.id = ctx[\"label\"][\"id\"] + \"::\" + semantic_name",
                "Use stable target-qualified unit identifiers. Each case also contains name, suite, status, attempts, and runner_metadata.",
            ),
            entry(
                "filtering.case_filtering = \"runner_args\"",
                "Declare this only when every value in `ctx[\"test\"][\"filters\"]` is translated exactly into native runner arguments. Otherwise declare `unsupported` and ignore no requested filters.",
            ),
            entry(
                "sharding = {\"supported\": True, \"granularity\": \"file\"}",
                "Enable automatic batching only when exact filters and batch-isolated outputs are implemented. Granularity is target, file, or case.",
            ),
            entry(
                "runner exit status and results.status",
                "The runner exits unsuccessfully when the test run fails and writes a matching failed normalized record when possible. A successful process status must never normalize a runner crash or incomplete terminal result as passed.",
            ),
        ],
        maintenance_invariants: vec![
            "Fetch and inspect the external rule or plugin that is authoritative for the requested behavior.",
            "Model only the requested target and its necessary dependency closure; leave unrelated nodes in the source build.",
            "Record the upstream system, symbol, web address, adoption intent, and the content digest of every complete fetched source with source_reference(...). Re-fetch and compare that digest before maintaining the adaptation.",
            "Keep ecosystem interpretation in the project module; use only generic Struo primitives in the executor.",
            "Declare command arguments, inputs, outputs, cleanup, and directories explicitly instead of hiding setup in a shell command.",
            "Validate the module, validate target tables, validate the workspace, execute the requested verb, and inspect fresh evidence.",
        ],
        starter: r#"def _generated_text_impl(ctx):
    out = declare_output(ctx["attr"]["output"])
    write_path(out, "\n".join(ctx["attr"]["lines"]) + "\n")
    return {
        "label_id": ctx["label"]["id"],
        "generated_file": out,
    }

generated_text = target_kind(
    docs = "Writes declared lines to a generated text file.",
    attrs = [
        attr("output", "string", required = True, configurable = False),
        attr("lines", "list<string>", required = True),
    ],
    providers = ["generated_file"],
    verbs = [verb("build", ["default"])],
    impl = _generated_text_impl,
)
"#,
        lint_starter: LINT_STARTER,
        lint_target_starter: LINT_TARGET_STARTER,
        lint_adapter_starter: LINT_ADAPTER_STARTER,
        normalized_lint_result_example: normalized_lint_result_example(),
        test_starter: r#"def _project_path(ctx, path):
    package = ctx["label"]["package"]
    if package:
        return package + "/" + path
    return path

def _scripted_test_impl(ctx):
    batch_id = ctx["test"]["batch_id"]
    test_dir = ctx["build_dir"] + "/test" + (("/batches/" + batch_id) if batch_id else "")
    results = test_dir + "/test_results.json"
    log = test_dir + "/scripted-test.log"
    program = _project_path(ctx, ctx["attr"]["program"])
    tool = host_which(ctx["attr"].get("tool") or "python3")
    tool_identity = tool + "\x00" + host_command([tool, "--version"], merge_stderr = True)
    filters = ctx["test"]["filters"]
    argv = [
        tool,
        program,
        "--struo-results", results,
        "--struo-log", log,
        "--struo-target", ctx["label"]["id"],
    ] + (ctx["attr"].get("args") or [])
    for test_filter in filters:
        argv.extend(["--struo-test-unit", test_filter])
    test_info = {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {
            "type": "scripted",
            "display_name": "Script-backed test",
            "metadata": {},
        },
        "command": {"argv": argv, "env": {}, "cwd": "."},
        "outputs": {
            "results": results,
            "logs": [log],
            "native_results": [],
            "coverage": [],
        },
        "listing": {"supported": True, "strategy": "normalized_results"},
        "filtering": {"case_filtering": "runner_args"},
        "sharding": {"supported": False},
        "retries": {"supported": False, "default_attempts": 1},
        "execution": {
            "cacheable": True,
            "timeout_ms": ctx["attr"].get("timeout_ms"),
            "run_from_workspace_root": True,
        },
        "labels": ctx["attr"].get("labels") or [],
        "metadata": {},
    }
    if ctx["verb"] == "test":
        run_action(
            argv = argv,
            inputs = glob(ctx["srcs"]),
            outputs = [results, log],
            create_dirs = [test_dir],
            toolchain_identity = tool_identity,
            identifier = "scripted_test:" + ctx["label"]["id"],
        )
    return {
        "label_id": ctx["label"]["id"],
        "test_discovery_inputs": glob(ctx["srcs"]),
        "test_info": test_info,
    }

scripted_test = target_kind(
    docs = "Runs a script-backed test adapter that writes normalized Struo results.",
    attrs = [
        attr("program", "string", required = True, docs = "Package-relative adapter program that is also included in srcs.", configurable = False),
        attr("tool", "string", default = "\"python3\"", docs = "Host executable used to run the adapter.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed before Struo filter arguments.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through test discovery."),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
    ],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"])],
    impl = _scripted_test_impl,
)
"#,
        test_target_starter: r#"load("modules/scripted_test.star", "scripted_test")

modules(paths = ["modules/*.star"])

scripted_test(
    name = "scripted_tests",
    srcs = ["tests/test_adapter.py"],
    program = "tests/test_adapter.py",
    labels = ["scripted"],
)
"#,
        normalized_test_result_example: json!({
            "schema": "struo.test_results.v1",
            "target": "scripted_tests",
            "runner": {
                "type": "scripted",
                "metadata": {}
            },
            "status": "passed",
            "summary": {
                "total": 1,
                "passed": 1,
                "failed": 0,
                "skipped": 0,
                "flaky": 0
            },
            "cases": [{
                "id": "scripted_tests::case-name",
                "name": "case-name",
                "suite": "scripted",
                "status": "passed",
                "attempts": [{ "status": "passed" }],
                "runner_metadata": {}
            }],
            "artifacts": {
                "logs": [".struo/out/scripted_tests/test/scripted-test.log"],
                "native_results": []
            }
        }),
    }
}

fn normalized_lint_result_example() -> Value {
    json!({
        "schema": "struo.lint_results.v1",
        "target": "lint",
        "status": "completed",
        "complete": true,
        "summary": {
            "total": 1,
            "errors": 0,
            "warnings": 1,
            "notes": 0
        },
        "findings": [{
            "analyzer": "TODO checker",
            "rule_id": "todo",
            "severity": "warning",
            "message": "Resolve this TODO before merging.",
            "location": {
                "path": "src/example.txt",
                "line": 1,
                "column": 1
            }
        }],
        "artifacts": {
            "portable_report": ".struo/out/lint/lint/report.sarif"
        }
    })
}

const fn entry(signature: &'static str, purpose: &'static str) -> ContractEntry {
    ContractEntry { signature, purpose }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_exposes_declarations_actions_and_maintenance_loop() {
        let contract = module_authoring_contract();
        assert!(contract.declaration_source.contains("def target_kind("));
        assert!(contract
            .declaration_source
            .contains("def source_reference("));
        assert!(contract.declaration_source.contains("def native_project("));
        assert!(contract
            .analysis_primitives
            .iter()
            .any(|entry| entry.signature == "host_directory_exists(path, no_follow = False)"));
        assert!(contract
            .action_primitives
            .iter()
            .any(|entry| entry.signature.starts_with("run_action(")));
        assert!(contract
            .action_primitives
            .iter()
            .any(|entry| entry.signature.starts_with("materialize_host_file(")));
        assert!(contract
            .action_primitives
            .iter()
            .any(|entry| entry.signature.starts_with("materialize_host_tree(")));
        assert!(contract
            .schema_invariants
            .iter()
            .any(|invariant| invariant.contains("attr.default")));
        assert!(contract.resolver_contract.iter().any(
            |entry| entry.signature == "{targets, fallback_targets, roots, attrs, dependents}"
        ));
        assert!(contract
            .native_project_contract
            .iter()
            .any(|entry| entry.signature.starts_with("native_project(")));
        assert!(contract
            .test_contract
            .iter()
            .any(|entry| entry.signature.contains("struo_test_info")));
        assert!(contract
            .lint_contract
            .iter()
            .any(|entry| entry.signature.contains("struo_lint_info")));
        assert!(contract
            .lint_starter
            .contains("success_exit_codes = success_codes"));
        assert!(contract.lint_starter.contains("struo.lint_info.v1"));
        assert!(contract.lint_target_starter.contains("scripted_lint(\n"));
        assert!(contract
            .lint_adapter_starter
            .contains("\"version\": \"2.1.0\""));
        assert_eq!(
            contract.normalized_lint_result_example["schema"],
            "struo.lint_results.v1"
        );
        let lint_module = format!("{}\n{}", contract.declaration_source, contract.lint_starter);
        let engine = crate::analysis::AnalysisEngine::from_source(lint_module).unwrap();
        assert!(engine.target_kind_has_impl("scripted_lint"));
        assert!(contract.test_starter.contains("ctx[\"test\"][\"filters\"]"));
        assert!(contract.test_starter.contains("struo.test_info.v1"));
        assert!(contract.test_target_starter.contains("scripted_test(\n"));
        assert_eq!(
            contract.normalized_test_result_example["schema"],
            "struo.test_results.v1"
        );
        let test_module = format!("{}\n{}", contract.declaration_source, contract.test_starter);
        let engine = crate::analysis::AnalysisEngine::from_source(test_module).unwrap();
        assert!(engine.target_kind_has_impl("scripted_test"));
        assert!(contract
            .maintenance_invariants
            .iter()
            .any(|invariant| invariant.contains("dependency closure")));
    }
}
