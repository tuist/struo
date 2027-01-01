use serde_json::{json, Value};

use crate::commands::triggers::schema::{
    declaration as trigger_schema, observation as trigger_event_schema,
};

/// Build the MCP `tools/list` wire projection from the shared catalog.
pub(super) fn tool_definitions(allow_run: bool) -> Vec<Value> {
    tool_catalog()
        .into_iter()
        .filter(|tool| allow_run || !tool_requires_allow_run(tool.name))
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": format!("{}\n\n{}", tool.description, tool.long_description),
                "inputSchema": tool.input_schema,
                "outputSchema": {
                    "type": "object",
                    "properties": { "result": {} },
                    "required": ["result"],
                    "additionalProperties": false
                },
                "annotations": tool_annotations(tool.name),
            })
        })
        .collect()
}

pub(crate) fn tool_requires_allow_run(name: &str) -> bool {
    matches!(
        name,
        "struo_run_tests"
            | "struo_exec_script"
            | "struo_build_target"
            | "struo_export_artifacts"
            | "struo_publish_artifacts"
            | "struo_lint_target"
            | "struo_validate_actions"
            | "struo_run_target"
            | "struo_start_target"
            | "struo_runtime_status"
            | "struo_runtime_logs"
            | "struo_stop_runtime"
            | "struo_apply_edit"
            | "struo_edit_triggers"
            | "struo_activate_triggers"
            | "struo_run_trigger"
            | "struo_export_graph_repro"
            | "struo_refresh_toolchain_facts"
            | "struo_edit_toolchain"
            | "struo_lock"
    )
}

fn tool_annotations(name: &str) -> Value {
    let read_only = name.starts_with("struo_query_")
        || matches!(
            name,
            "struo_search_docs"
                | "struo_read_docs"
                | "struo_list_target_kinds"
                | "struo_get_target"
                | "struo_fetch_external_source"
                | "struo_validate_module"
                | "struo_validate_target"
                | "struo_validate_workspace"
                | "struo_validate_script"
                | "struo_runtime_status"
                | "struo_runtime_logs"
                | "struo_list_triggers"
                | "struo_validate_trigger"
                | "struo_plan_trigger"
                | "struo_check_toolchain_facts"
        );
    let destructive = matches!(
        name,
        "struo_apply_edit"
            | "struo_stop_runtime"
            | "struo_edit_triggers"
            | "struo_activate_triggers"
            | "struo_export_graph_repro"
    );
    let idempotent = read_only
        || matches!(
            name,
            "struo_build_target"
                | "struo_lint_target"
                | "struo_runtime_status"
                | "struo_runtime_logs"
                | "struo_refresh_toolchain_facts"
                | "struo_edit_toolchain"
        );
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": idempotent,
        "openWorldHint": matches!(name, "struo_fetch_external_source" | "struo_publish_artifacts" | "struo_lock"),
    })
}

/// A single MCP tool, structured so the same record drives the
/// runtime `tools/list` reply and the generated reference page. The
/// fields cover both surfaces: `description` is the one-liner the
/// agent host sees in `tools/list`, `long_description` is the
/// markdown body rendered below the input schema on the reference,
/// and `example_return` is a JSON snippet shown as a worked example.
pub struct ToolDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub long_description: &'static str,
    pub input_schema: Value,
    pub example_return: &'static str,
}

/// All tools `struo mcp` exposes, in the same order they appear in
/// `tools/list` and on the reference page.
#[allow(clippy::too_many_lines)]
pub fn tool_catalog() -> Vec<ToolDefinition> {
    let mut tools = vec![
        ToolDefinition {
            name: "struo_query_artifacts",
            description: "Show whether a target can export artifacts, and how, without building it.",
            long_description: "Returns whether the target supports exporting, the shape of what it declares, the size limits for metadata, and the commands that publish it. Interfaces with a version Struo does not know are returned as data and never run. Matches `struo query artifacts <target>`.",
            input_schema: json!({"type": "object", "properties": {"target": {"type": "string"}}, "required": ["target"]}),
            example_return: r#"{"schema":"struo.artifact_contract.v1","target":"site","supported":true}"#,
        },
        ToolDefinition {
            name: "struo_export_artifacts",
            description: "Build a target and export its artifacts to a local directory.",
            long_description: "Requires `struo mcp --allow-run`. Copies the declared outputs into a self-contained package directory named by the digest of its contents. Does not publish anything or start remote compute; use `struo_publish_artifacts` to publish. `output` selects the parent directory. `config` takes `KEY=VALUE` configuration overrides. Matches `struo artifact export <target>`.",
            input_schema: json!({"type": "object", "properties": {"target": {"type": "string"}, "output": {"type": "string"}, "config": {"type": "array", "items": {"type": "string"}}}, "required": ["target"]}),
            example_return: r#"{"schema":"struo.artifact_export.v1","directory":"/work/project/.struo/artifacts/<digest>"}"#,
        },
        ToolDefinition {
            name: "struo_publish_artifacts",
            description: "Publish a target's artifacts through an infrastructure provider.",
            long_description: "Requires `struo mcp --allow-run` and authorization to publish to the selected infrastructure. Publishes to the provider in `use_infrastructure(artifacts = ...)` unless `provider` names another; `local` keeps artifacts of any type on this computer. Check the provider's supported formats and retry guarantees before publishing or retrying. A cache hit never skips publication. Publishing does not run the published content. `track` labels the publication and does not change the digest of the content. `config` takes `KEY=VALUE` configuration overrides. Matches `struo artifact publish <target>`.",
            input_schema: json!({"type": "object", "properties": {"target": {"type": "string"}, "provider": {"type": "string"}, "track": {"type": "string"}, "config": {"type": "array", "items": {"type": "string"}}}, "required": ["target"]}),
            example_return: r#"{"schema":"struo.artifact_publication.v1","provider":"local","target":"site","url":"file:///work/project/.struo/artifacts/<digest>/"}"#,
        },
        ToolDefinition {
            name: "struo_search_docs",
            description: "Search the offline documentation for this version of Struo.",
            long_description: "Enter a question or keywords (up to 256 characters) to find features, commands, flags and MCP tools. Returns up to ten matches with excerpts, ranked by title, heading and text. Pass a match's id to `struo_read_docs`. Matches `struo query docs \"remote cache\"`.",
            input_schema: json!({"type":"object","properties":{"query":{"type":"string","minLength":1,"maxLength":256}},"required":["query"]}),
            example_return: r#"{"matches":[{"id":"reference/cli/build","title":"struo build","excerpt":"Build a target."}]}"#,
        },
        ToolDefinition {
            name: "struo_read_docs",
            description: "Read a bundled Struo documentation page or section as Markdown.",
            long_description: "Pass an id from `struo_search_docs`, including its #heading for a single section. Omit the suffix for the full page. Matches `struo query docs --page reference/cli/build`.",
            input_schema: json!({"type":"object","properties":{"page":{"type":"string","minLength":1}},"required":["page"]}),
            example_return: r###"{"id":"reference/cli/build#synopsis","markdown":"## Synopsis\n\n```text\nstruo build [OPTIONS] [TARGET]\n```\n\n"}"###,
        },
        ToolDefinition {
            name: "struo_query_workspace",
            description: "Show which workspace Struo uses, whether its graph loads, and which tools to call next.",
            long_description: "Call this first when filesystem tools and the Struo server may have different working directories. Every other Struo tool uses the workspace in `root`. The result also gives the target operating system and architecture, the tokens that `select()` matches in order, whether the root `struo.star` exists, the packages, and the number of targets. An error while loading the graph is part of the result and does not fail the call. Matches `struo query workspace --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"root\": \"/work/project\",\n  \"configuration\": {\n    \"os\": \"linux\",\n    \"arch\": \"aarch64\",\n    \"tokens\": [\"linux-arm64\", \"linux-aarch64\", \"linux\", \"arm64\", \"aarch64\", \"default\"]\n  },\n  \"root_manifest\": { \"path\": \"/work/project/struo.star\", \"exists\": false },\n  \"target_count\": 0,\n  \"packages\": [],\n  \"empty\": true,\n  \"suggested_calls\": [\n    { \"tool\": \"struo_list_target_kinds\", \"arguments\": {}, \"reason\": \"Discover a target kind and starter for this empty workspace.\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_query_workflows",
            description: "List the workflows a repository offers: its triggers and loops.",
            long_description: "Reads only the root `struo.star` and the files it loads, without walking the repository, loading the graph, or running build tools. Each record has an `id`, its `source` (`trigger` or `loop`), the `path` that declares it, the events it starts `on`, the JSON Schema of each input, and the `run` command that starts it. `source` and `id` together identify a record. Pass `at` to read the definitions from a commit. Pass `event` with `at` to add `started`, and a `reason` when it is false; the event's `revision` is the commit under test, and `at` is where the rules come from. A definition that cannot be read appears in `diagnostics`, so the list is complete only when `diagnostics` is empty. Matches `struo query workflows --at <rev> --event <path> --format json`.",
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "at": { "type": "string", "description": "Commit to read the definitions from. The working tree when omitted." },
                    "event": trigger_event_schema()
                },
                "dependentRequired": { "event": ["at"] }
            }),
            example_return: "{\n  \"schema\": \"struo.workflows.v1\",\n  \"definition_revision\": \"4be1c09d2a71e5f3c0b8d9a6e2f417c3b5d8a901\",\n  \"workflows\": [{\n    \"id\": \"workflows/fix-issue\",\n    \"source\": \"loop\",\n    \"path\": \"struo.star\",\n    \"on\": [],\n    \"inputs\": { \"issue\": { \"type\": \"object\" } },\n    \"run\": [\"struo\", \"run\", \"workflows/fix-issue\"]\n  }],\n  \"diagnostics\": []\n}",
        },
        ToolDefinition {
            name: "struo_list_triggers",
            description: "List the triggers in the root struo.star and the ones in effect.",
            long_description: "`triggers` lists what `struo.star` declares now, and `activation` holds the triggers in effect. Editing `struo.star` does not change `activation`; `struo_activate_triggers` does. Does not load the graph or evaluate project modules. Matches `struo query triggers`.",
            input_schema: json!({ "type": "object", "properties": {} }),
            example_return: "{\"schema\":\"struo.triggers.v1\",\"triggers\":[],\"diagnostics\":[],\"activation\":null}",
        },
        ToolDefinition {
            name: "struo_validate_trigger",
            description: "Check one proposed trigger: its event, its refs or ref patterns, and what it runs.",
            long_description: "Takes `{ trigger: { id, on: { event, refs }, invoke: [{ target | affected, verb, configuration: { os, arch, tokens, platform?, flags? } }] } }`. Each entry of `invoke` names one `target`, or sets `affected: true` with the verb `test` to run the tests the change affects. Always give `os`, `arch`, and `tokens`; use an empty list when no extra tokens are needed. `platform` names a platform and `flags` maps flag names to values. The root `struo.star` declares both, and they apply as `--config` values. They are checked when the trigger runs, not here. Does not load the graph or evaluate project modules, so a valid trigger can still name a target that does not exist or fails. Matches `struo query validate-trigger --file <path>`.",
            input_schema: json!({
                "type": "object",
                "properties": { "trigger": trigger_schema() },
                "required": ["trigger"]
            }),
            example_return: "{\"valid\":true,\"diagnostics\":[]}",
        },
        ToolDefinition {
            name: "struo_edit_triggers",
            description: "Create, replace, or delete triggers in the root struo.star without activating them.",
            long_description: "Requires `struo mcp --allow-run`. Applies the operations in order, either all or none. An `update` replaces the whole trigger with that `id`. The triggers in effect stay as they are until you call `struo_activate_triggers`. Matches `struo edit triggers --file <path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "operations": {
                        "type": "array",
                        "items": {
                            "oneOf": [
                                {
                                    "type": "object", "additionalProperties": false,
                                    "properties": {
                                        "op": { "type": "string", "const": "create" },
                                        "trigger": trigger_schema()
                                    },
                                    "required": ["op", "trigger"]
                                },
                                {
                                    "type": "object", "additionalProperties": false,
                                    "properties": {
                                        "op": { "type": "string", "const": "update" },
                                        "id": { "type": "string" },
                                        "trigger": trigger_schema()
                                    },
                                    "required": ["op", "id", "trigger"]
                                },
                                {
                                    "type": "object", "additionalProperties": false,
                                    "properties": {
                                        "op": { "type": "string", "const": "delete" },
                                        "id": { "type": "string" }
                                    },
                                    "required": ["op", "id"]
                                }
                            ]
                        }
                    }
                },
                "required": ["operations"]
            }),
            example_return: "{\"applied\":true,\"changed\":true,\"path\":\"/work/project/struo.star\"}",
        },
        ToolDefinition {
            name: "struo_activate_triggers",
            description: "Put the triggers of a commit into effect.",
            long_description: "Requires `struo mcp --allow-run`. Replaces the triggers in effect with the ones that `struo.star` declares at `revision`, a full commit hash. Edits that are not committed have no effect. The activation is local to this workspace. It does not prove where an event came from or authorize a required check on the code host. Matches `struo edit activate-triggers --revision <full-sha>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "revision": { "type": "string", "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$" }
                },
                "required": ["revision"]
            }),
            example_return: "{\"activated\":true}",
        },
        ToolDefinition {
            name: "struo_plan_trigger",
            description: "Show what an activated trigger would run for an event, without running it.",
            long_description: "Compares the event and ref with the trigger's event and ref patterns, and returns the targets or affected tests it selects, with their verbs and configurations. Does not load the graph, evaluate project modules, verify where the event came from, or publish a status. To run the trigger, call `struo_run_trigger`. Matches `struo query trigger-plan <id> --file <event-path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "event": trigger_event_schema()
                },
                "required": ["id", "event"]
            }),
            example_return: "{\"schema\":\"struo.trigger_selection.v1\",\"mode\":\"simulation\",\"contract_generation\":\"019b0000-0000-7000-8000-000000000000\",\"definition_revision\":\"0123456789012345678901234567890123456789\",\"observation\":{\"event\":\"vcs.ref_changed\",\"ref\":\"refs/heads/main\",\"revision\":\"0123456789012345678901234567890123456789\"},\"trigger\":{\"id\":\"verify-main\",\"on\":{\"event\":\"vcs.ref_changed\",\"refs\":[\"refs/heads/main\"]},\"invoke\":[{\"target\":\"checks/core\",\"verb\":\"test\",\"configuration\":{\"os\":\"linux\",\"arch\":\"x86_64\",\"tokens\":[]}}]}}",
        },
        ToolDefinition {
            name: "struo_run_trigger",
            description: "Run everything an activated trigger selects for an event, on this computer.",
            long_description: "Requires `struo mcp --allow-run`. Runs the trigger's targets or affected tests with the configurations it declares, within the server's memory budget. Struo does not verify where the event came from, and the event grants no permissions. Isolation, credentials, and reporting a status to the code host stay with the CI job that runs the server. If any part fails, the call returns `isError` together with the full result. Matches `struo run --trigger <id> --event <event-path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "event": trigger_event_schema()
                },
                "required": ["id", "event"]
            }),
            example_return: "{\"schema\":\"struo.trigger_run.v1\",\"mode\":\"simulation\",\"status\":\"failed\",\"error\":\"configured trigger target is missing\"}",
        },
        ToolDefinition {
            name: "struo_query_targets",
            description: "List every declared target in the workspace, optionally filtered by target kind.",
            long_description: "Returns one entry per target with its id, package, name, kind, visibility rules, dependencies, and verbs, as `struo query targets --format json` does. For a target's sources and attributes, call `struo_get_target`. Pass `target` to get that target and everything it depends on. It also accepts the path of a script with `# struo` lines, whose record has `inputs` and `outputs`. Pass `kind` to get only one target kind. A target that needs a tool this computer does not have, such as a platform SDK, stays in the list with its `diagnostics`; any other loading error fails the call. A target that cannot be built for the current configuration has `incompatible`, which lists the `unmet` tokens of `target_compatible_with`. When the cause is a dependency, `through` gives the chain that leads to it.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Return only this target and what it depends on. The path of a script, such as `scripts/build.sh`, works even when no `struo.star` names it."
                    },
                    "kind": {
                        "type": "string",
                        "description": "Restrict results to a target kind discovered through `struo_list_target_kinds`."
                    }
                }
            }),
            example_return: "[\n  { \"id\": \"packages/core/Core\", \"package\": \"packages/core\", \"name\": \"Core\",\n    \"kind\": \"library\", \"visibility\": [\"subtree:apps\"], \"deps\": [],\n    \"dependency_edges\": {}, \"verbs\": [\"build\"] },\n  { \"id\": \"apps/service/Service\", \"package\": \"apps/service\", \"name\": \"Service\",\n    \"kind\": \"application\", \"visibility\": [], \"deps\": [\"packages/core/Core\"],\n    \"dependency_edges\": { \"plugins\": [\"tools/compiler/Plugin\"] },\n    \"verbs\": [\"build\", \"run\"] }\n]",
        },
        ToolDefinition {
            name: "struo_query_verbs",
            description: "List a target's verbs (`build`, `lint`, `run`, `test`) and what each produces and needs.",
            long_description: "Returns the target's id and kind, and one entry per verb. `output_groups` names what running the verb produces, and `requires_outputs` names what must be built first. Matches `struo query verbs <target> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Canonical target id, such as `apps/service/Service`."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"id\": \"apps/service/Service\",\n  \"kind\": \"application\",\n  \"verbs\": [\n    { \"name\": \"build\", \"output_groups\": [\"default\", \"package\"],\n      \"requires_outputs\": [] },\n    { \"name\": \"run\", \"output_groups\": [\"default\"],\n      \"requires_outputs\": [\"package\"] }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_query_schema",
            description: "Return the schema of a target kind: its attributes, dependencies, providers, verbs, and starter examples.",
            long_description: "Read this before you write a target of this kind. Each attribute has its type and says whether it is required, whether `select()` can set it (`configurable`), and which values it allows. Do not use attributes marked `implemented: false`: validation rejects them. The schema also lists the providers that dependencies must have, the providers the target gives, the tools it needs, and `source_references`, the rules of other build systems it corresponds to. Call `struo_query_example` to read the files of an example. Matches `struo query schema <kind> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "description": "Target kind to introspect. Discover names with `struo_list_target_kinds`."
                    }
                },
                "required": ["kind"]
            }),
            example_return: "{\n  \"kind\": \"library\",\n  \"docs\": \"Reusable library target...\",\n  \"attrs\": [\n    { \"name\": \"mode\", \"ty\": \"string\", \"required\": false,\n      \"configurable\": true, \"implemented\": true }\n  ],\n  \"verbs\": [ { \"name\": \"build\", \"output_groups\": [\"default\"], \"requires_outputs\": [] } ],\n  \"providers\": [\"linkable\", \"module\"],\n  \"source_references\": [\n    { \"system\": \"Example Build\", \"symbol\": \"example_library\",\n      \"url\": \"https://example.com/example_library\", \"use_when\": \"...\",\n      \"content_digest\": \"...\" }\n  ],\n  \"examples\": [\n    {\n      \"slug\": \"library-minimal\",\n      \"name\": \"Minimal library\",\n      \"use_when\": \"...\"\n    }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_query_example",
            description: "Return every file of one starter example of a target kind.",
            long_description: "`struo_list_target_kinds` and `struo_query_schema` list the slugs. Adapt the starter to the project instead of copying it: its source files, target names, and paths are samples. Text files have `contents`; binary files have `contents_base64`. To write a whole starter to disk, or one with binary files, use a script that reads the JSON output of the matching command, `struo query example <kind> <slug> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "description": "Target kind that owns the example."
                    },
                    "slug": {
                        "type": "string",
                        "description": "Example slug from the target kind schema."
                    }
                },
                "required": ["kind", "slug"]
            }),
            example_return: "{\n  \"slug\": \"library-minimal\",\n  \"name\": \"Minimal library\",\n  \"use_when\": \"...\",\n  \"files\": [\n    { \"path\": \"struo.star\", \"contents\": \"library(\\n    name = \\\"Core\\\",\\n...\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_list_target_kinds",
            description: "Find target kinds by ecosystem or task, with a description and starter examples for each.",
            long_description: "Start here to choose a target kind. When the request names ecosystems or test runners, put all of their names in one short `query`, copied from the request. Struo returns the kinds of every one it recognizes and ignores general words, so one call covers a repository with several languages. Omit `query` when you do not know what to look for. `source_references` names the rules of other build systems that a kind can partly replace. Then call `struo_query_schema` for each kind you choose. Matches `struo query target-kinds --query <text> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Short ecosystem, target-kind family, or intent text copied from the user's request."
                    }
                }
            }),
            example_return: "[\n  {\n    \"kind\": \"library\",\n    \"docs\": \"Reusable library target...\",\n    \"source_references\": [\n      { \"system\": \"Example Build\", \"symbol\": \"example_library\",\n        \"url\": \"https://example.com/example_library\", \"use_when\": \"...\",\n        \"content_digest\": \"...\" }\n    ],\n    \"examples\": [\n      { \"slug\": \"library-minimal\", \"name\": \"Minimal library\", \"use_when\": \"...\" }\n    ]\n  }\n]",
        },
        ToolDefinition {
            name: "struo_query_module_contract",
            description: "Return everything needed to write a project module, which defines a target kind of your own.",
            long_description: "Use this when no existing target kind covers an external rule or plugin. Returns the Starlark helpers that declare a kind, the rules its schema must follow, the fields of the implementation's `ctx`, the functions that inspect the computer and declare actions, the line that registers the module, and the steps to maintain it. Includes working starters for a general, a lint, and a test kind, with example results. Check the module with `struo_validate_module`. Matches `struo query module-contract --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"language\": \"Starlark\",\n  \"registration\": \"modules(paths = [\\\"modules/*.star\\\"])\\n\",\n  \"schema_invariants\": [\"attr.default is optional schema documentation and must be a string...\"],\n  \"context_fields\": [\n    { \"signature\": \"ctx[\\\"attr\\\"]\", \"purpose\": \"Typed target attributes.\" }\n  ],\n  \"action_primitives\": [\n    { \"signature\": \"write_path(path, content)\", \"purpose\": \"Declare a portable file-writing action.\" },\n    { \"signature\": \"materialize_host_file(source, destination)\", \"purpose\": \"Snapshot a content-verified absolute host toolchain file into a workspace output.\" },\n    { \"signature\": \"materialize_host_tree(source, destination)\", \"purpose\": \"Snapshot a content-verified absolute host directory into a workspace output.\" }\n  ],\n  \"starter\": \"def _generated_text_impl(ctx): ...\",\n  \"lint_starter\": \"def _scripted_lint_impl(ctx): ...\",\n  \"lint_target_starter\": \"load(\\\"modules/lint.star\\\", \\\"scripted_lint\\\")\\n...\",\n  \"lint_adapter_starter\": \"import argparse\\nimport json\\n...\",\n  \"normalized_lint_result_example\": {\n    \"schema\": \"struo.lint_results.v1\",\n    \"status\": \"completed\"\n  },\n  \"test_starter\": \"def _scripted_test_impl(ctx): ...\"\n}",
        },
        ToolDefinition {
            name: "struo_fetch_external_source",
            description: "Fetch source code, metadata, or documentation in UTF-8 from a public HTTPS address.",
            long_description: "Use it to read the original rule, plugin, registry record, or build system reference before you write a Struo target kind for it. Accepts only public HTTPS addresses, does not follow redirects, and returns at most 1 MiB. The result has the content, its media type, digest, and size, and `truncated`, which is true when the content was cut. Matches `struo query external-source <url> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "Public HTTPS address for external source code, metadata, or documentation."
                    },
                    "max_bytes": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 1_048_576,
                        "default": 262_144,
                        "description": "Maximum response bytes to return."
                    }
                },
                "required": ["url"]
            }),
            example_return: "{\n  \"url\": \"https://example.com/rules/example.rule\",\n  \"content_type\": \"text/plain\",\n  \"content_digest\": \"...\",\n  \"byte_count\": 4120,\n  \"truncated\": false,\n  \"content\": \"rule implementation...\"\n}",
        },
        ToolDefinition {
            name: "struo_validate_module",
            description: "Check a project's Starlark module and return the target kinds it defines, before struo.star registers it.",
            long_description: "Call it after you write or change a module and before you declare targets that use it. Evaluates the one file at `path` and returns the schemas of its target kinds, or diagnostics that say how to repair it. Matches `struo query validate-module <path> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Workspace-relative path to a Starlark module file."
                    }
                },
                "required": ["path"]
            }),
            example_return: "{\n  \"valid\": true,\n  \"path\": \"modules/generated_text.star\",\n  \"target_kinds\": [\n    { \"kind\": \"generated_text\", \"providers\": [\"generated_file\"], \"verbs\": [ { \"name\": \"build\", \"output_groups\": [\"default\"] } ] }\n  ],\n  \"diagnostics\": []\n}",
        },
        ToolDefinition {
            name: "struo_get_target",
            description: "Return one target with its sources, dependencies, attributes, verbs, and providers.",
            long_description: "Pass the `id` from a `struo_query_targets` summary. The result has the id in `label.id`, dependencies in `deps`, dependencies with a named role in `dependency_edges`, and attributes in `attrs`. Read these before you edit the target. Matches `struo query target <target> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Canonical target id, such as `packages/core/Core`."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"label\": { \"package\": \"packages/core\", \"name\": \"Core\", \"id\": \"packages/core/Core\" },\n  \"kind\": \"library\",\n  \"srcs\": [\"src/**/*.src\"],\n  \"visibility\": [\"subtree:apps\"],\n  \"deps\": [],\n  \"dependency_edges\": { \"plugins\": [\"tools/compiler/Plugin\"] },\n  \"attrs\": {},\n  \"verbs\": [ { \"name\": \"build\", \"output_groups\": [\"default\"], \"requires_outputs\": [] } ],\n  \"providers\": [\"linkable\", \"module\"]\n}",
        },
        ToolDefinition {
            name: "struo_query_tests",
            description: "List the targets that have a `test` verb.",
            long_description: "Call this first to find tests, before you run or filter them. Returns each target's kind, dependencies, labels, and the path of its results, and its test runner when the kind reports one. Matches `struo query tests --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "[\n  {\n    \"id\": \"tests/unit\",\n    \"kind\": \"test_suite\",\n    \"deps\": [],\n    \"runner\": \"unit\",\n    \"labels\": [\"fast\"],\n    \"results_path\": \".struo/out/tests/unit/test/test_results.json\"\n  }\n]",
        },
        ToolDefinition {
            name: "struo_query_affected_tests",
            description: "List the test targets that changed files can affect, with the reason for each.",
            long_description: "A test is affected when a changed file is an input of the test or of something it depends on, even if the file no longer exists. A file that is no target's input, such as a package manifest, counts as part of the nearest package, and selects the tests that depend on that package. A change to the root `struo.star`, to a module the graph uses, or to a file outside every package selects every test. To run the tests, pass the same paths to `struo_run_tests`. Matches `struo query affected-tests --changed-path <path> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "changed_paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Workspace-relative changed paths. An empty list returns every test target."
                    }
                }
            }),
            example_return: "[\n  {\n    \"id\": \"tests/unit\",\n    \"kind\": \"test_suite\",\n    \"reasons\": [\"changed test input `tests/unit/spec.src`\"]\n  }\n]",
        },
        ToolDefinition {
            name: "struo_query_test_plan",
            description: "Return a test plan: which tests to run, why, and in which batches.",
            long_description: "Saved to a file, the plan can run on another computer with `struo test --plan <file> --batch <id>`, without copying anything else from this one. Select tests with `target` or `changed_paths`, never both. A plan always covers whole targets; choose the batches when you run it. The result gives the reason for each selected test, the test cases Struo knows, and the inputs and configuration the plan is for. When Struo does not know a target's test cases, or they are out of date, the target is one batch. Run it completely with `struo_run_tests` and query again to get batches by file or case. Batch ids do not depend on how many workers run or where. Matches `struo query test-plan --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "changed_paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Workspace-relative changed paths. An empty list creates a full test plan."
                    },
                    "target": {
                        "type": "string",
                        "description": "Explicit canonical test target. Conflicts with changed_paths."
                    },
                    "coverage_selection": {
                        "type": "boolean",
                        "default": false,
                        "description": "Opt in to approximate whole-target exclusion using coverage history from the infrastructure provider. Executes native inventory discovery, so requires --allow-run. Requires changed_paths and conflicts with target. Missing or incompatible evidence retains graph-selected work."
                    }
                },
                "additionalProperties": false
            }),
            example_return: "{\n  \"schema\": \"struo.portable_test_plan.v1\",\n  \"id\": \"<bound plan digest>\",\n  \"plan\": {\n    \"schema\": \"struo.test_plan.v1\",\n    \"id\": \"<scope digest>\",\n    \"selection\": {\n      \"schema\": \"struo.test_selection.v1\",\n      \"policy\": { \"mode\": \"affected\", \"safety\": \"conservative\", \"evidence\": \"declared_graph_and_package_ownership\" },\n      \"changed_paths\": [\"src/lib.src\"],\n      \"unmatched_paths\": [],\n      \"tests\": [{ \"id\": \"tests/unit\", \"kind\": \"test_suite\", \"reasons\": [\"changed dependency `lib` input `src/lib.src`\"] }]\n    },\n    \"batches\": [{ \"id\": \"<batch digest>\", \"target\": \"tests/unit\", \"test_filters\": [] }]\n  },\n  \"bindings\": [{ \"target\": \"tests/unit\", \"fingerprint\": \"<input digest>\", \"manifest\": null }]\n}",
        },
        ToolDefinition {
            name: "struo_run_tests",
            description: "Run test targets by id, or the tests that changed files can affect.",
            long_description: "Requires `struo mcp --allow-run`. Pass `target` or `targets` to run exactly those. Otherwise, `changed_paths` selects the tests as `struo_query_affected_tests` does.\n\nWith exactly one target you can run less. `test_unit` runs one id from `struo_query_test_manifest`, if the target kind supports filtering. `test_batch` runs one batch id from the target's current plan, and cannot be combined with `test_unit` or `changed_paths`. An unknown or outdated batch id fails before anything runs, and the error suggests current ones.\n\nBatches run on local workers, the longest first, judged by earlier runs that did not use the cache. `jobs` limits the workers and does not change the plan or batch ids. `summary_only` returns totals without the test cases.\n\nFailed tests come back as a normal result with `success: false`, not as a tool error. `plan` describes what just ran. `next_plan` is made after the run, from the test cases it found, so use it to see how the next run is divided into batches by file or case. The result also has each batch's attempts and test results.\n\nMatches `struo test <target> --format json` with `--test-unit <unit>` or `--test-batch <id>`, and `struo test --changed-path <path> --jobs <count> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Single canonical target id to run, such as `tests/unit`."
                    },
                    "targets": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Canonical target ids to run. Used with `target`, this is deduplicated before execution."
                    },
                    "changed_paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Workspace-relative changed paths. Used only when no explicit target is supplied; an empty list runs every discovered test target."
                    },
                    "jobs": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 256,
                        "description": "Maximum local workers. Defaults to available host parallelism and never changes plan or batch identity."
                    },
                    "test_unit": {
                        "type": "string",
                        "description": "Run one stable unit identifier returned by struo_query_test_manifest. Requires exactly one explicit target."
                    },
                    "test_batch": {
                        "type": "string",
                        "description": "Run one batch ID from the target's current struo_query_test_plan. Requires exactly one explicit target; conflicts with test_unit and changed_paths."
                    },
                    "summary_only": {
                        "type": "boolean",
                        "description": "Replace case-level normalized results with compact struo.test_results_summary.v1 totals."
                    }
                }
            }),
            example_return: "{\n  \"plan\": { \"schema\": \"struo.test_plan.v1\", \"id\": \"<executed plan digest>\", \"selection\": {}, \"batches\": [] },\n  \"next_plan\": { \"schema\": \"struo.test_plan.v1\", \"id\": \"<next plan digest>\", \"selection\": {}, \"batches\": [] },\n  \"schedule\": {\n    \"schema\": \"struo.test_schedule.v1\",\n    \"id\": \"<attempt-specific digest>\",\n    \"plan_id\": \"<executed plan digest>\",\n    \"strategy\": \"longest_estimated_duration_first_dynamic\",\n    \"workers\": 2,\n    \"attempts\": [{ \"batch_id\": \"<stable batch digest>\", \"placement\": \"local\", \"worker\": \"local-1\", \"status\": \"passed\" }]\n  },\n  \"runs\": [\n    {\n      \"batch_id\": \"<stable batch digest>\",\n      \"target\": \"tests/unit\",\n      \"exit_code\": 0,\n      \"success\": true,\n      \"record\": { \"target\": \"tests/unit\", \"verb\": \"test\" },\n      \"results\": { \"schema\": \"struo.test_results.v1\", \"status\": \"passed\" },\n      \"stderr\": \"\"\n    }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_query_test_results",
            description: "Return the results of a target's last test run, or of one test case in it.",
            long_description: "Reads the saved results in the `struo.test_results.v1` format. Runs nothing and does not load the graph, so it works even when `struo.star` is missing or broken. Set `summary_only` for totals without the test cases.\n\nTo inspect one failure, set `case` to the exact id of a test case, which returns a `struo.test_case_result.v1` record. `attempt` picks one of its attempts, counted from 1 in the order the test runner listed them, which may differ from the order in time. It defaults to the last. An attempt number is not a retry by Struo and can mean something else in another run. `case` cannot be combined with `summary_only`, and `attempt` requires `case`.\n\nA case record keeps the status of the target, the case, and the attempt apart, with every field the test runner wrote. `results_digest` is the BLAKE3 digest of the results file. `target_artifacts` lists paths only: Struo does not check that the files exist (`artifact_availability` is `not_checked`) or read them. The suggested rerun command runs the whole target with the current configuration, so it may not reproduce the same result.\n\nWith `case`, the results file can be at most 16777216 bytes and the record at most 1048576 bytes of compact JSON; the response itself can be larger. Errors have a `code`, `target`, `attribute`, and `repairs`. Matches `struo query test-results <target> --case <id> --attempt <position> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Canonical target id, such as `tests/unit`."
                    },
                    "summary_only": {
                        "type": "boolean",
                        "description": "Return struo.test_results_summary.v1 status, totals, runner, and artifacts without case-level records."
                    },
                    "case": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Exact retained case id to inspect; conflicts with summary_only."
                    },
                    "attempt": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "One-based producer attempt array position within case; requires case. Defaults to the last element."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"schema\": \"struo.test_results.v1\",\n  \"target\": \"tests/unit\",\n  \"runner\": { \"type\": \"native\", \"metadata\": {} },\n  \"status\": \"passed\",\n  \"summary\": { \"total\": 1, \"passed\": 1, \"failed\": 0, \"skipped\": 0, \"flaky\": 0 },\n  \"cases\": [{ \"id\": \"tests/unit::case_name\", \"name\": \"case_name\", \"suite\": \"tests/unit\", \"status\": \"passed\", \"attempts\": [{ \"status\": \"passed\" }], \"runner_metadata\": {} }],\n  \"artifacts\": { \"logs\": [], \"native_results\": [] }\n}",
        },
        ToolDefinition {
            name: "struo_query_test_manifest",
            description: "List the test cases found in a target's last results, with ids for running one.",
            long_description: "Pass a unit's `id` to `struo_run_tests` as `test_unit`, but only when `case_filtering` is `runner_args`. When the target has no results yet, the manifest says `whole_target_fallback` and has no units; run the whole target once to fill it. Matches `struo query test-manifest <target> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Canonical target identifier, such as `tests/unit`."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"schema\": \"struo.test_manifest.v1\",\n  \"id\": \"<stable digest>\",\n  \"target\": \"tests/unit\",\n  \"runner\": \"native\",\n  \"source\": \"normalized_results\",\n  \"listing_supported\": true,\n  \"case_filtering\": \"runner_args\",\n  \"units\": [{ \"id\": \"tests/unit::case_name\", \"name\": \"case_name\", \"suite\": \"tests/unit\" }]\n}",
        },
        ToolDefinition {
            name: "struo_query_test_attempts",
            description: "List earlier runs of test batches, with how long each took.",
            long_description: "Returns what `struo_run_tests` and `struo test --changed-path` recorded. Each record has the plan, batch, worker, status, cache state, start and end times, duration, and the estimate that decided its place in the queue. `target` keeps one test target, and `limit` the newest records. Matches `struo query test-attempts --target <target> --limit <count> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Optional canonical test target id."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "default": 20,
                        "description": "Newest matching attempts to return."
                    }
                }
            }),
            example_return: "[\n  {\n    \"schema\": \"struo.test_batch_attempt.v1\",\n    \"plan_id\": \"<stable plan digest>\",\n    \"batch_id\": \"<stable batch digest>\",\n    \"target\": \"tests/unit\",\n    \"placement\": \"local\",\n    \"worker\": \"local-1\",\n    \"duration_ms\": 842,\n    \"status\": \"passed\",\n    \"cache\": \"miss\"\n  }\n]",
        },
        ToolDefinition {
            name: "struo_query_verification",
            description: "Return the saved report of a reproducibility check, without running it again.",
            long_description: "Start a check with `verify_reproducible` on `struo_build_target` or `struo_exec_script`. The report says separately whether both runs succeeded, whether their artifacts match, and whether their logs match. It has the result of each run, the paths of the artifacts, a limited list of the files that differ, and what the check does not cover. Two matching runs do not prove that the work is reproducible. Reports and artifacts stay in this workspace and are never published automatically. Matches `struo query verification <id> --format json`.",
            input_schema: json!({ "type": "object", "properties": { "id": { "type": "string", "description": "Verification UUID returned by a completed check." } }, "required": ["id"] }),
            example_return: "{\n  \"schema\": \"struo.verification.v1\",\n  \"id\": \"019a0000-0000-7000-8000-000000000001\",\n  \"success\": true,\n  \"execution_succeeded\": true,\n  \"artifacts_match\": true,\n  \"logs_match\": false\n}",
        },
        ToolDefinition {
            name: "struo_query_evidence",
            description: "List evidence: records of what Struo ran, and of review findings.",
            long_description: "By default, returns the five newest action results. `struo exec`, `struo run`, `struo build`, `struo lint`, and `struo test` write one for each action. Pass `subject` to keep one command, target, or target and verb, such as `cli` or `cli:test`, and `limit` for 1 to 100 records.\n\nFor actions of the graph, `input_fingerprint` lists a digest for each source, dependency, toolchain, command, environment, and module input. Compare two records to see which input changed; the values of commands and environment variables are not included. Evidence is history. It does not prove that the inputs are still the same, so run the verb when you need a current result.\n\nSet `type` to `findings` to read recorded review findings instead. Findings are claims: `recorded_by` says who supplied them, and `concluded_by` says who reached them according to the recorder. Never record findings to satisfy a check. Set `at` to a revision to group findings by subject and reviewer. Each group says whether its newest review that applies is `fresh`, `stale` (with the changed paths, when the reviewed commit is present), or `unknown` (with a reason). `stale` keeps only the stale and unknown groups, at `HEAD` unless you set `at`, and `all` lists every record with its freshness. `groups_total` counts every group, so a short list does not mean that the rest is fresh.\n\nMatches `struo query evidence --format json` with `--limit`, `--type`, `--status`, `--concluded-by`, `--at`, `--stale`, and `--all`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "subject": {
                        "type": "string",
                        "description": "Optional subject id or subject-verb pair, such as `cli` or `cli:test`."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "default": 5,
                        "description": "Maximum number of newest matching records, or of findings groups, to return."
                    },
                    "type": {
                        "type": "string",
                        "enum": ["action_result", "findings"],
                        "description": "Record type. Defaults to `action_result`, or to `findings` when `at`, `stale`, or `all` is set."
                    },
                    "status": {
                        "type": "string",
                        "enum": ["passed", "failed", "open", "clear"],
                        "description": "`passed` or `failed` for action results; `open` or `clear` for findings."
                    },
                    "concluded_by": {
                        "type": "string",
                        "description": "Findings by this reviewer, as `kind:identity` such as `model:review-bot`, or a bare identity."
                    },
                    "at": {
                        "type": "string",
                        "description": "Revision at which to report findings freshness, such as `HEAD`."
                    },
                    "stale": {
                        "type": "boolean",
                        "default": false,
                        "description": "Report only findings groups that are stale or unknown at `at`, which defaults to `HEAD`."
                    },
                    "all": {
                        "type": "boolean",
                        "default": false,
                        "description": "List every findings record with its freshness instead of grouping."
                    }
                }
            }),
            example_return: "[\n  {\n    \"schema\": \"struo.evidence.v1\",\n    \"id\": \"8d65122cd9dcddc8d5d9a8458ff42a40fe3dd7acbd4e0563fd7f9e8fb19b0c44\",\n    \"kind\": \"action_result\",\n    \"subject\": { \"kind\": \"target\", \"id\": \"cli\", \"verb\": \"test\" },\n    \"status\": \"passed\",\n    \"action_digest\": \"0476bde2e7d8d1a64d9bd6f589ef5b443d0f60b71e2ad6f1c5bd7a2c4c41223f\",\n    \"input_digest\": \"8ed3f6ad685b959ead7022518e1af76cd816f8e8ec7ccd5f5814ccfb820e6a41\",\n    \"input_fingerprint\": {\n      \"schema\": \"struo.input_fingerprint.v1\",\n      \"input_digest\": \"8ed3f6ad685b959ead7022518e1af76cd816f8e8ec7ccd5f5814ccfb820e6a41\",\n      \"components\": [\n        {\n          \"category\": \"source\",\n          \"label\": \"src/lib.rs\",\n          \"digest\": \"1111111111111111111111111111111111111111111111111111111111111111\"\n        },\n        {\n          \"category\": \"dependency\",\n          \"label\": \"core\",\n          \"digest\": \"2222222222222222222222222222222222222222222222222222222222222222\"\n        }\n      ]\n    },\n    \"cache\": \"miss\",\n    \"exit_code\": 0,\n    \"stdout\": \"b439bb065d84034c2e7172c1709eb28797c9bd7f2c64c5d1a1d9c1118f6f9d7e\",\n    \"created_at_unix_ms\": 1812345678901\n  }\n]",
        },
        ToolDefinition {
            name: "struo_query_loop_runs",
            description: "List loop runs in this workspace, newest first.",
            long_description: "Returns the runs of `loop` targets that `struo run <loop>` started here. Each run reports its loop, key, status (`running`, `waiting`, `needs_attention`, `nothing_to_change`, `passed`, `failed`, or `fenced`, when a changed definition replaced it), the reason, the latest commit, how many send-backs it used, and each step's status. Pass `target` to keep one loop's runs. Reading runs never advances them. Matches `struo query loop-runs --loop <loop> --limit <count> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Optional loop target id, such as `workflows/fix-issue`." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20, "description": "Newest runs to return." }
                }
            }),
            example_return: "{\n  \"schema\": \"struo.loop_runs.v1\",\n  \"runs\": [{\n    \"schema\": \"struo.loop_report.v1\",\n    \"run\": \"019b3c5e-...\",\n    \"loop\": \"workflows/fix-issue\",\n    \"key\": \"412\",\n    \"status\": \"waiting\",\n    \"reason\": \"`approved` is pending\",\n    \"retries\": 1,\n    \"steps\": [{ \"step\": \"write\", \"status\": \"changed\" }]\n  }]\n}",
        },
        ToolDefinition {
            name: "struo_query_loop_audit",
            description: "Show the secrets and outbound requests that a loop run's steps used.",
            long_description: "Returns a record for each secret a step read and each outbound request its proxy allowed or refused, with the step, attempt, and action it belongs to. Records never contain secret values or URL query strings. A run keeps a limited number of them, and `dropped` counts the ones that did not fit. Pass `step` to keep one step's records. Matches `struo query loop-audit <run> --step <step> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "run": { "type": "string", "description": "Run id from struo_query_loop_runs." },
                    "step": { "type": "string", "description": "Optional step name." }
                },
                "required": ["run"]
            }),
            example_return: "{\n  \"schema\": \"struo.loop_audit.v1\",\n  \"run\": \"019b3c5e-...\",\n  \"loop\": \"workflows/fix-issue\",\n  \"dropped\": 0,\n  \"records\": [{ \"kind\": \"secret\", \"record\": { \"secret\": \"forge-write\", \"source_kind\": \"env\", \"attribution\": { \"step\": \"open_pull_request\", \"attempt\": 1 } } }]\n}",
        },
        ToolDefinition {
            name: "struo_query_graph_fingerprint",
            description: "Return one digest of the whole graph, to compare checkouts or computers.",
            long_description: "The digest covers every target declaration, the contents of every declared source file, the root `struo.star`, and `mise.toml` and `mise.lock` if they exist. Identical checkouts on different computers have the same digest. When two digests differ, compare `components`, which gives the category, label, and digest of each target, source, toolchain file, and manifest. Set `include_sources`, `include_toolchain`, or `include_manifest` to false to leave a category out, for example to compare only the structure of the graph. Matches `struo query graph-fingerprint [--no-sources --no-toolchain --no-manifest] --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "include_sources": {
                        "type": "boolean",
                        "default": true,
                        "description": "Fold resolved source file contents into the digest."
                    },
                    "include_toolchain": {
                        "type": "boolean",
                        "default": true,
                        "description": "Fold the `mise.toml` and `mise.lock` declarations into the digest."
                    },
                    "include_manifest": {
                        "type": "boolean",
                        "default": true,
                        "description": "Fold the root `struo.star` manifest into the digest."
                    }
                }
            }),
            example_return: "{\n  \"schema\": \"struo.graph_fingerprint.v1\",\n  \"digest\": \"a046fc32a4c232b7320b4249d630ec5a4fef9ae8c3313a65754f33cc31375676\",\n  \"target_count\": 2,\n  \"source_count\": 1,\n  \"components\": [\n    { \"category\": \"target\", \"label\": \"pkg/lib\", \"digest\": \"1111111111111111111111111111111111111111111111111111111111111111\" },\n    { \"category\": \"source\", \"label\": \"pkg/lib.rs\", \"digest\": \"2222222222222222222222222222222222222222222221111111111111111111\" },\n    { \"category\": \"toolchain\", \"label\": \"mise.toml\", \"digest\": \"3333333333333333333333333333333333333333333333333333333333333333\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_export_graph_repro",
            description: "Export a copy of the workspace's native projects, without their code, and draft an issue about a graph problem.",
            long_description: "Requires `struo mcp --allow-run`. Use it when a native project's graph fails to load or differs from what the native build system builds, instead of changing the project to work around Struo. Writes `.struo/graph-repro`, replacing only the files of an earlier export there, and sends nothing.\n\n`workspace/` has the same files as every native project. Native manifests and committed toolchain facts keep their contents. Sources that Struo reads to work out the graph keep only the lines it reads, such as imports. Every other file is empty. `repro.json` records the Struo version, the platform, the loaded graph, diagnostics, and the loading error if there is one. In it, the paths of the workspace and home directory become `$WORKSPACE` and `$HOME`. Credentials in copied URLs and values of environment attributes become `<redacted>`.\n\n`ISSUE.md` is a drafted issue based only on those facts, and `graph-repro.tar.gz` is the archive to attach to it. `issue` in the result gives the repository, title, body file, and a prefilled link. Ask the user to review the copied and reduced files and `repro.json` before opening the issue, and to attach the archive in the browser. Matches `struo query graph-repro --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"schema\": \"struo.graph_repro_export.v1\",\n  \"directory\": \"/work/project/.struo/graph-repro\",\n  \"archive\": \"/work/project/.struo/graph-repro/graph-repro.tar.gz\",\n  \"copied\": [\"project.lock\", \"project.native\"],\n  \"redacted_count\": 42,\n  \"target_count\": null,\n  \"load_error\": \"loading graph: target kind resolver failed for `native`\",\n  \"issue\": {\n    \"repository\": \"tuist/struo\",\n    \"title\": \"Native graph fails to load: native\",\n    \"body_path\": \"/work/project/.struo/graph-repro/ISSUE.md\",\n    \"url\": \"https://github.com/tuist/struo/issues/new?title=...\"\n  }\n}",
        },
        ToolDefinition {
            name: "struo_query_toolchain_facts",
            description: "Report whether the committed facts of each toolchain are valid, without running a toolchain.",
            long_description: "Facts are what Struo knows about the installation that a `toolchain(...)` entry in the root `struo.star`, called an instance, stands for. Each instance is `valid`, `missing`, `stale`, or `unsupported`. One that is not valid has a `code`, a `message`, and `repairs`, such as the refresh command to run on a computer with the toolchain. `ok` is false when any instance is not valid. Does not check the schema of a facts record, which only the target kind that reads it knows. To measure the installation itself, call `struo_check_toolchain_facts`. Matches `struo query toolchain-facts [instance]`.",
            input_schema: json!({"type": "object", "properties": {"instance": {"type": "string"}}}),
            example_return: "{\n  \"schema\": \"struo.toolchain_facts.v1\",\n  \"ok\": false,\n  \"instances\": [\n    {\"instance\": {\"name\": \"compiler-12\", \"family\": \"example-compiler\"}, \"state\": \"stale\", \"code\": \"toolchain_facts_stale\", \"repairs\": [\"run `struo edit refresh-toolchain-facts compiler-12` on a machine with the toolchain\"]}\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_check_toolchain_facts",
            description: "Measure installed toolchains again and compare them with their committed facts, writing nothing.",
            long_description: "Measures each installation in two places with different system images, without using any cache. `executors` names up to two infrastructures to measure on, whose executors Struo must supervise; if you name fewer than two, this computer is the other place. `sources` reports each place, its image identity, and the digest of its record. An instance fails with `toolchain_facts_unverifiable` when no two suitable places have different images, `toolchain_facts_disagree` when their records differ, and `toolchain_facts_stale` when they agree on a record that differs from the committed one. Matches `struo query check-toolchain-facts [instance] [--executor NAME]...`.",
            input_schema: json!({"type": "object", "properties": {
                "instance": {"type": "string"},
                "executors": {"type": "array", "items": {"type": "string"}, "maxItems": 2}
            }}),
            example_return: "{\"ok\": false, \"instances\": [{\"instance\": \"compiler-12\", \"outcome\": \"failed\", \"code\": \"toolchain_facts_stale\", \"sources\": [{\"place\": \"a worker of infrastructure `pool`\", \"identity\": \"image sha256:...\", \"digest\": \"sha256:...\"}, {\"place\": \"this host\", \"identity\": \"host ...\", \"digest\": \"sha256:...\"}]}]}",
        },
        ToolDefinition {
            name: "struo_refresh_toolchain_facts",
            description: "Measure installed toolchains again and update their facts files.",
            long_description: "Requires `struo mcp --allow-run`. Updates all of an instance's files together or none of them, and reports `committed`, `unchanged`, or `failed` for each instance. `committed` means the files were written; it does not make a Git commit. Calling it again after a lost response is safe. If the facts file or the instance in `struo.star` changes during the call, the instance fails with `toolchain_facts_conflict` and its files stay as they were.\n\n`executors` names an infrastructure on whose worker to measure, so a computer without the toolchain can refresh its facts. Without it, Struo measures on this computer. An executor whose commands Struo does not supervise fails with `toolchain_guard_unavailable`.\n\n`verify` measures in two places with different system images, without caches, and writes only when both records agree. The places are the named executor and this computer, or two named executors. `sources` reports both. Without agreement, it writes nothing and fails with `toolchain_facts_unverifiable` or `toolchain_facts_disagree`. `force`, `add_set`, and `prune_sets` are accepted but have no effect in this version. Matches `struo edit refresh-toolchain-facts [instance...]`.",
            input_schema: json!({"type": "object", "properties": {
                "instances": {"type": "array", "items": {"type": "string"}},
                "executors": {"type": "array", "items": {"type": "string"}, "maxItems": 2},
                "verify": {"type": "boolean"},
                "force": {"type": "boolean"},
                "add_set": {"type": "boolean"},
                "prune_sets": {"type": "boolean"}
            }}),
            example_return: "{\"ok\": true, \"instances\": [{\"instance\": \"compiler-12\", \"outcome\": \"unchanged\", \"digest\": \"sha256:...\"}]}",
        },
        ToolDefinition {
            name: "struo_lock",
            description: "Pin the versions of dependencies and tools in struo.lock/.",
            long_description: "Requires `struo mcp --allow-run`. Call it when a build fails with `lock.stale`. Without arguments, it keeps every pin the manifests still accept, adds missing ones, and removes unused ones. `update` moves the packages or tools in `packages`, or all of them when you name none, to the newest versions the manifests accept. `check` writes nothing and reports `ok: false` when a file is out of date. Matches `struo lock [--check] [--update [NAME[@VERSION]...]]`.",
            input_schema: json!({"type": "object", "properties": {
                "update": {"type": "boolean"},
                "check": {"type": "boolean"},
                "packages": {"type": "array", "items": {"type": "string"}}
            }}),
            example_return: "{\n  \"schema\": \"struo.lock.v1\",\n  \"ok\": true,\n  \"projects\": [\n    {\"path\": \"struo.lock/crates\", \"changed\": true, \"packages\": 12, \"changes\": [{\"name\": \"crates/serde\", \"from\": [\"1.0.219\"], \"to\": [\"1.0.228\"]}], \"notes\": []}\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_edit_toolchain",
            description: "Add, change, or remove a `toolchain(...)` entry, called an instance, in the root struo.star.",
            long_description: "Requires `struo mcp --allow-run`. Fields you leave out keep their value. `select`, `platforms`, and `components` replace the whole value. `clear_components` removes `components`, so the family's defaults apply, and `remove` deletes the instance. Struo checks the result with the rules it uses to load `struo.star`. If the check fails, it does not write the file, and `diagnostics` says how to repair the call. Matches `struo edit toolchain <instance>`.",
            input_schema: json!({"type": "object", "properties": {
                "instance": {"type": "string"},
                "family": {"type": "string"},
                "select": {"type": "object"},
                "platforms": {"type": "array", "items": {"type": "string"}},
                "components": {"type": "array", "items": {"type": "string"}},
                "clear_components": {"type": "boolean"},
                "facts": {"type": "string"},
                "default": {"type": "boolean"},
                "remove": {"type": "boolean"}
            }, "required": ["instance"]}),
            example_return: "{\"ok\": true, \"applied\": true, \"changed\": true, \"path\": \"/work/project/struo.star\"}",
        },
        ToolDefinition {
            name: "struo_validate_script",
            description: "Check the `# struo` lines of a script, and return what they declare.",
            long_description: "Call it before `struo_exec_script`. Put the lines directly after the shebang, one value each, in quotes: `# struo input \"input.txt\"` and `# struo output \"output.txt\"`. Plural names, colons, and unquoted paths are invalid. Returns the script's runtime, inputs, outputs, the scripts it needs, fingerprints, names of environment variables, working directory, and its policies for remote execution and symbolic links in outputs. A script with mistakes returns `{ valid: false, diagnostics: [...] }`. Matches `struo query script <path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Workspace-relative annotated script path."
                    }
                },
                "required": ["path"]
            }),
            example_return: "{\n  \"valid\": true,\n  \"path\": \"scripts/build.sh\",\n  \"contract\": {\n    \"path\": \"scripts/build.sh\",\n    \"runtime\": \"sh\",\n    \"runtime_args\": [],\n    \"inputs\": [\"src/**\"],\n    \"outputs\": [\"dist/**\"],\n    \"needs\": [],\n    \"fingerprints\": [],\n    \"env_vars\": []\n  }\n}",
        },
        ToolDefinition {
            name: "struo_exec_script",
            description: "Run a script with `# struo` lines, or reuse its cached result.",
            long_description: "Requires `struo mcp --allow-run`. Checks the script's `# struo` lines first, as `struo_validate_script` does. Returns standard output, standard error, the exit code, the action digest, whether the result came from the cache, and the matching evidence, and writes the declared outputs. To check that the cache works, call it twice without changing the inputs. Matches `struo exec --script <path>`.\n\nSet `verify_reproducible` to check whether the script gives the same result twice. It then runs the script and the scripts it needs in two private copies of the workspace, each with an empty Struo cache, and returns a `struo.verification.v1` report that compares artifacts and logs separately. It keeps both results and does not change the outputs in the workspace. The caches of other tools, absolute paths, network services, and other side effects are not isolated, so make sure the user agrees to running the script repeatedly. Matches `struo exec --verify-reproducible --script <path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Workspace-relative annotated script path."
                    },
                    "args": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Arguments passed to the script after its path."
                    },
                    "verify_reproducible": {
                        "type": "boolean", "default": false,
                        "description": "Run and retain two private trials instead of normal cached execution. Returns struo.verification.v1."
                    }
                },
                "required": ["path"]
            }),
            example_return: "{\n  \"path\": \"scripts/build.sh\",\n  \"success\": true,\n  \"exit_code\": 0,\n  \"stdout\": \"built\\n\",\n  \"stderr\": \"\",\n  \"record\": {\n    \"action_digest\": \"0476bde2e7d8d1a64d9bd6f589ef5b443d0f60b71e2ad6f1c5bd7a2c4c41223f\",\n    \"cache\": \"hit\",\n    \"exit_code\": 0\n  },\n  \"evidence_subject\": \"0476bde2e7d8d1a64d9bd6f589ef5b443d0f60b71e2ad6f1c5bd7a2c4c41223f\",\n  \"evidence\": []\n}",
        },
        ToolDefinition {
            name: "struo_build_target",
            description: "Build a target and everything it depends on.",
            long_description: "Requires `struo mcp --allow-run`. The cache depends on what the targets declare, so even the first build in a new workspace can reuse results made elsewhere. The result has the exit code, messages from Struo and its tools in `stderr`, and up to 64 KiB of each log the target declares in `captured_stdout` and `captured_stderr`, which are null when it declares none. A failed build comes back as a normal result with `success: false`, not as a tool error. Matches `struo build <target> --format json`.\n\nSet `verify_reproducible` to check whether the target builds the same way twice. It then builds the target and its dependencies in two private copies of the workspace, each with an empty Struo cache, and returns a `struo.verification.v1` report that compares artifacts and logs separately. It keeps both results and does not change the outputs in the workspace. The caches of other tools, absolute paths, network services, and other side effects are not isolated. Matches `struo build --verify-reproducible <target>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Target id to build, such as `apps/service/Service` or `./Service`."
                    },
                    "verify_reproducible": {
                        "type": "boolean", "default": false,
                        "description": "Run and retain two private trials instead of normal cached execution. Returns struo.verification.v1."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"target\": \"apps/service/Service\",\n  \"verb\": \"build\",\n  \"exit_code\": 0,\n  \"success\": true,\n  \"record\": {\n    \"target\": \"apps/service/Service\",\n    \"kind\": \"application\",\n    \"verb\": \"build\",\n    \"cache\": \"miss\",\n    \"outputs\": [\".struo/out/apps/service/Service/package\"]\n  },\n  \"stderr\": \"\"\n}",
        },
        ToolDefinition {
            name: "struo_lint_target",
            description: "Lint a target and return the findings.",
            long_description: "Requires `struo mcp --allow-run`. Runs the analyzer with the project's own configuration and returns its findings in one format for every analyzer, `struo.lint_results.v1`. Warnings and errors give `success: false`, and the result still lists every finding. Struo caches the analyzer's output in the Static Analysis Results Interchange Format (SARIF). Matches `struo lint <target> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Target id whose lint verb should run."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"target\": \"quality/python/lint\",\n  \"verb\": \"lint\",\n  \"exit_code\": 1,\n  \"success\": false,\n  \"record\": {\n    \"schema\": \"struo.lint_results.v1\",\n    \"target\": \"quality/python/lint\",\n    \"status\": \"completed\",\n    \"complete\": true,\n    \"summary\": {\"total\": 1, \"errors\": 0, \"warnings\": 1, \"notes\": 0},\n    \"findings\": [{\"analyzer\": \"ruff\", \"rule_id\": \"F401\", \"severity\": \"warning\", \"message\": \"imported but unused\"}]\n  },\n  \"stderr\": \"\"\n}",
        },
        ToolDefinition {
            name: "struo_validate_actions",
            description: "Run a target's actions in a private sandbox to find files they use without declaring them.",
            long_description: "Requires `struo mcp --allow-run`, because it runs the target's commands. Does not use the action cache. Reports changes to files that the action does not declare, in the sandbox and in the real workspace, and says how to repair the inputs and outputs.\n\nOn Linux (x86-64 and arm64) and macOS it also traces reads. Each workspace file that the action tried to read without declaring it becomes an `undeclared_read` diagnostic. Struo then adds the file and runs the action again, so one call reports every undeclared read up to the point where the action succeeds. On Linux, `host_reads` lists the files read outside the workspace. When reads cannot be traced, the action has a `trace_unavailable` diagnostic and is not valid, because undeclared reads may be missing.\n\nSome things are not found. Declared inputs that the action never reads are not reported. Reads by another process, such as a daemon reached over a socket, are not seen; the report lists a socket connection as a limitation. On macOS, a command that applies its own sandbox fails, because Struo traces with Seatbelt and its sandboxes cannot be nested; the report lists this as a limitation too. Linux traces with ptrace. Matches `struo query validate-actions <target> --verb <name>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Canonical target id." },
                    "verb": { "type": "string", "default": "build", "description": "Verb to validate." },
                    "action": { "type": "integer", "minimum": 0, "description": "Optional zero-based action index." }
                },
                "required": ["target"]
            }),
            example_return: "{\"valid\":false,\"target\":\"pkg/tool\",\"verb\":\"build\",\"actions_run\":1,\"diagnostics\":[{\"code\":\"undeclared_write\",\"target\":\"pkg/tool\",\"attribute\":\"outputs\",\"repairs\":[\"Declare this path as an output or stop writing it\"]}]}"
        },
        ToolDefinition {
            name: "struo_run_target",
            description: "Run a target, such as an app or a command, and wait for it to finish.",
            long_description: "Requires `struo mcp --allow-run`. Builds what the target needs first. Each target kind decides what `arguments` means, so read its schema with `struo_query_schema` before you pass any. Set `visible` to ask for a visible interface, if the kind supports one. Actions that cannot be cached run every time. The result has messages from Struo and its tools in `stderr`, and up to 64 KiB of the target's `stdout.log` and `stderr.log` in `captured_stdout` and `captured_stderr`, which are null when the target does not declare that log. To start a process and follow it while it runs, use `struo_start_target`. Matches `struo run <target> --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Target id to run, such as `apps/service/Service` or `./Service`."
                    },
                    "visible": {
                        "type": "boolean",
                        "description": "Request a visible runtime interface when the target kind supports one."
                    },
                    "arguments": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Target-kind-specific arguments supplied to the generic run verb. Inspect the target-kind schema before setting this field."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"target\": \"apps/service/Service\",\n  \"verb\": \"run\",\n  \"exit_code\": 0,\n  \"success\": true,\n  \"record\": {\n    \"target\": \"apps/service/Service\",\n    \"kind\": \"application\",\n    \"verb\": \"run\",\n    \"cache\": \"bypass\",\n    \"outputs\": []\n  },\n  \"stderr\": \"\"\n}",
        },
        ToolDefinition {
            name: "struo_start_target",
            description: "Start a target in the background and return its session id.",
            long_description: "Requires `struo mcp --allow-run`. Returns at once, while the process keeps running. Pass the `session_id` to `struo_runtime_status`, `struo_runtime_logs`, and `struo_stop_runtime`. Standard output and standard error are saved under `.struo/runtime/<session_id>/`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Target id to start, such as `tools/demo/LaunchService` or `./LaunchService`."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"session_id\": \"tools-demo-LaunchService-123-1812345678901\",\n  \"target\": \"tools/demo/LaunchService\",\n  \"status\": \"starting\",\n  \"session_dir\": \".struo/runtime/tools-demo-LaunchService-123-1812345678901\",\n  \"stdout\": \".struo/runtime/tools-demo-LaunchService-123-1812345678901/stdout.log\",\n  \"stderr\": \".struo/runtime/tools-demo-LaunchService-123-1812345678901/stderr.log\"\n}",
        },
        ToolDefinition {
            name: "struo_runtime_status",
            description: "Return the status of a target that `struo_start_target` started.",
            long_description: "`status` can be `starting`, `running`, `stopping`, `stopped`, `exited`, or `failed`. Struo reads it from `.struo/runtime/<session_id>/session.json`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "session_id": {
                        "type": "string",
                        "description": "Session id returned by `struo_start_target`."
                    }
                },
                "required": ["session_id"]
            }),
            example_return: "{\n  \"session_id\": \"tools-demo-LaunchService-123-1812345678901\",\n  \"target\": \"tools/demo/LaunchService\",\n  \"status\": \"running\",\n  \"pid\": 4242\n}",
        },
        ToolDefinition {
            name: "struo_runtime_logs",
            description: "Read the output of a target that `struo_start_target` started.",
            long_description: "Returns one record per line of standard output and standard error. Pass `source` to get only one of them, and the `cursor` of an earlier record to get only newer ones.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "session_id": {
                        "type": "string",
                        "description": "Session id returned by `struo_start_target`."
                    },
                    "source": {
                        "type": "string",
                        "enum": ["stdout", "stderr"],
                        "description": "`stdout` or `stderr`."
                    },
                    "cursor": {
                        "type": "string",
                        "description": "Cursor returned by a previous log record."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of records to return."
                    }
                },
                "required": ["session_id"]
            }),
            example_return: "{\n  \"session_id\": \"tools-demo-LaunchService-123-1812345678901\",\n  \"records\": [\n    { \"cursor\": \"stdout:000000000000\", \"source\": \"stdout\", \"level\": \"info\", \"message\": \"ready\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_stop_runtime",
            description: "Ask a target that `struo_start_target` started to stop.",
            long_description: "The process may still be running when the call returns. Call `struo_runtime_status` to see whether it has stopped.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "session_id": {
                        "type": "string",
                        "description": "Session id returned by `struo_start_target`."
                    }
                },
                "required": ["session_id"]
            }),
            example_return: "{\n  \"session_id\": \"tools-demo-LaunchService-123-1812345678901\",\n  \"target\": \"tools/demo/LaunchService\",\n  \"status\": \"stopping\"\n}",
        },
        ToolDefinition {
            name: "struo_validate_workspace",
            description: "Check the whole graph for mistakes, without running anything.",
            long_description: "Call this after you write a starter or change `struo.star`, and before you build, run, or test. Checks the attributes of every target, duplicate ids, source patterns, and dependencies: missing ones, ones the target may not see, ones without the providers it needs, and cycles. Each diagnostic names the target and attribute, and suggests repairs. Matches `struo query validate-workspace`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"valid\": false,\n  \"target_count\": 1,\n  \"diagnostics\": [\n    {\n      \"code\": \"missing_dependency\",\n      \"message\": \"target `apps/service/Service` depends on missing target `packages/core/Core`\",\n      \"target\": \"apps/service/Service\",\n      \"attribute\": \"deps\",\n      \"repairs\": [\"Declare target `packages/core/Core` or remove it from `deps`\"]\n    }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_validate_target",
            description: "Check one proposed target against the schema of its kind, before you write it.",
            long_description: "Checks the name, the kind, the named dependency roles, that required attributes are present, and that every attribute exists and has the right type. Does not check that dependencies exist; `struo_validate_workspace` does that once the target is declared. Returns `{ valid: true }`, or `{ valid: false, diagnostics: [...] }`, where each diagnostic has a `code`, the `target` id, the `attribute` when there is one, and `repairs` you can apply. Matches `struo query validate-target --file <path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "object",
                        "description": "The target as an object with `name`, `kind`, optional `deps`, `dependencies`, `srcs`, and `attrs`."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"valid\": false,\n  \"diagnostics\": [\n    {\n      \"code\": \"missing_required_attr\",\n      \"message\": \"target kind `library` requires attribute `visibility`\",\n      \"target\": \"Core\",\n      \"attribute\": \"visibility\"\n    }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_apply_edit",
            description: "Create, update, or delete targets of one directory in the root struo.star.",
            long_description: "Requires `struo mcp --allow-run`. Applies all the operations or none. If `package` has no targets yet, Struo adds a function for it and the `directory(...)` call that names it. Only the arguments that change are rewritten, so `glob()`, `select()`, and other expressions in the rest stay. A target that a macro or loop declares is refused with `declared_indirectly`; edit the file directly instead.\n\nReturns `{ applied: true, changed: <bool>, path: <manifest path> }`. `changed` is false when the targets already are as requested, and then nothing is written. An invalid edit returns `{ applied: false, diagnostics: [...] }`, with the same diagnostics as `struo_validate_target`. Matches `struo edit apply --file <path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "package": {
                        "type": "string",
                        "description": "Package directory relative to the workspace root, such as `packages/core`. Use `\"\"` for the root manifest."
                    },
                    "operations": {
                        "type": "array",
                        "description": "Ordered list of operations. Each is `{ op: \"create\", target: {...} }`, `{ op: \"update\", target_name: \"...\", set: {...} }`, or `{ op: \"delete\", target_name: \"...\" }`. Target attributes go under `attrs`; other keys are rejected. `set.attrs` replaces every attribute, so include the ones to keep.",
                        "items": { "type": "object" }
                    }
                },
                "required": ["package", "operations"]
            }),
            example_return: "{\n  \"applied\": true,\n  \"changed\": true,\n  \"path\": \"struo.star\"\n}",
        },
    ];
    for tool in &mut tools {
        tool.input_schema["additionalProperties"] = Value::Bool(false);
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_tools_have_matching_cli_paths_and_mutation_gates() {
        let cases: &[(&str, &[&str], &[&str], bool)] = &[
            (
                "struo_list_triggers",
                &["query", "triggers"],
                &["query", "triggers"],
                false,
            ),
            (
                "struo_validate_trigger",
                &["query", "validate-trigger"],
                &["query", "validate-trigger"],
                false,
            ),
            (
                "struo_edit_triggers",
                &["edit", "triggers"],
                &["edit", "triggers"],
                true,
            ),
            (
                "struo_activate_triggers",
                &[
                    "edit",
                    "activate-triggers",
                    "--revision",
                    "0123456789012345678901234567890123456789",
                ],
                &["edit", "activate-triggers"],
                true,
            ),
            (
                "struo_plan_trigger",
                &[
                    "query",
                    "trigger-plan",
                    "verify-main",
                    "--file",
                    "event.json",
                ],
                &["query", "trigger-plan"],
                false,
            ),
            (
                "struo_run_trigger",
                &["run", "--trigger", "verify-main", "--event", "event.json"],
                &["run"],
                true,
            ),
        ];
        let catalog = tool_definitions(true);
        let read_only_catalog = tool_definitions(false);
        for (name, arguments, path, gated) in cases {
            let argv = std::iter::once("struo")
                .chain(arguments.iter().copied())
                .map(std::ffi::OsStr::new)
                .collect::<Vec<_>>();
            let cli = crate::cli::Cli::try_parse_from(&argv).unwrap();
            assert_eq!(cli.surface_path(), *path, "{name}");
            assert_eq!(cli.incomplete_command_help_path(), None, "{name}");
            let definition = catalog.iter().find(|tool| tool["name"] == *name).unwrap();
            assert_eq!(tool_requires_allow_run(name), *gated, "{name}");
            assert_eq!(definition["annotations"]["readOnlyHint"], !gated, "{name}");
            assert_eq!(
                read_only_catalog.iter().any(|tool| tool["name"] == *name),
                !gated,
                "{name}"
            );
        }
    }

    #[test]
    fn toolchain_tools_have_matching_cli_paths_and_mutation_gates() {
        let cases: &[(&str, &[&str], &[&str], bool)] = &[
            (
                "struo_query_toolchain_facts",
                &["query", "toolchain-facts", "compiler-12"],
                &["query", "toolchain-facts"],
                false,
            ),
            (
                "struo_check_toolchain_facts",
                &["query", "check-toolchain-facts", "--executor", "pool"],
                &["query", "check-toolchain-facts"],
                false,
            ),
            (
                "struo_refresh_toolchain_facts",
                &[
                    "edit",
                    "refresh-toolchain-facts",
                    "a",
                    "b",
                    "--force",
                    "--verify",
                ],
                &["edit", "refresh-toolchain-facts"],
                true,
            ),
            (
                "struo_edit_toolchain",
                &[
                    "edit",
                    "toolchain",
                    "compiler-12",
                    "--platform",
                    "linux-x86_64",
                ],
                &["edit", "toolchain"],
                true,
            ),
        ];
        let catalog = tool_definitions(true);
        for (name, arguments, path, gated) in cases {
            let argv = std::iter::once("struo")
                .chain(arguments.iter().copied())
                .map(std::ffi::OsStr::new)
                .collect::<Vec<_>>();
            let cli = crate::cli::Cli::try_parse_from(&argv).unwrap();
            assert_eq!(cli.surface_path(), *path, "{name}");
            let definition = catalog.iter().find(|tool| tool["name"] == *name).unwrap();
            assert_eq!(tool_requires_allow_run(name), *gated, "{name}");
            assert_eq!(definition["annotations"]["readOnlyHint"], !gated, "{name}");
        }
    }

    #[test]
    fn trigger_schemas_describe_closed_nested_objects_and_explicit_configuration() {
        fn assert_closed(value: &Value) {
            match value {
                Value::Object(object) => {
                    if object.get("type") == Some(&json!("object")) {
                        assert_eq!(object.get("additionalProperties"), Some(&json!(false)));
                    }
                    for nested in object.values() {
                        assert_closed(nested);
                    }
                }
                Value::Array(array) => {
                    for nested in array {
                        assert_closed(nested);
                    }
                }
                _ => {}
            }
        }

        for tool in tool_definitions(true).into_iter().filter(|tool| {
            tool["name"].as_str().unwrap().ends_with("_trigger")
                || tool["name"].as_str().unwrap().ends_with("_triggers")
        }) {
            assert_closed(&tool["inputSchema"]);
        }
        let declaration = trigger_schema();
        let invocation = &declaration["properties"]["invoke"]["items"];
        assert_eq!(
            invocation["properties"]["verb"]["enum"],
            json!(["build", "test", "run"])
        );
        assert_eq!(
            invocation["properties"]["configuration"]["required"],
            json!(["os", "arch", "tokens"])
        );
        assert_eq!(
            trigger_event_schema()["required"],
            json!(["event", "ref", "revision"])
        );
    }

    #[test]
    fn catalog_examples_stay_toolchain_neutral() {
        let catalog_text = tool_catalog()
            .into_iter()
            .flat_map(|tool| [tool.description, tool.long_description, tool.example_return])
            .collect::<Vec<_>>()
            .join("\n");

        for forbidden in [
            "android",
            "apple_",
            "cargo",
            "crates.io",
            "ios",
            "jvm",
            "npm",
            "swift",
            "xcode",
        ] {
            assert!(
                !catalog_text.to_ascii_lowercase().contains(forbidden),
                "catalog should not hardcode `{forbidden}` examples"
            );
        }
    }
}
