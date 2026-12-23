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
            let mut input_schema = tool.input_schema;
            if let Some(schema) = input_schema.as_object_mut() {
                schema.insert("additionalProperties".to_string(), Value::Bool(false));
            }
            json!({
                "name": tool.name,
                "description": format!("{}\n\n{}", tool.description, tool.long_description),
                "inputSchema": input_schema,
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

pub(super) fn tool_requires_allow_run(name: &str) -> bool {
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
            | "struo_materialize_example"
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
            "struo_list_target_kinds"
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
                | "struo_materialize_example"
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
    vec![
        ToolDefinition {
            name: "struo_query_artifacts",
            description: "Inspect a target's portable artifact export contract without building.",
            long_description: "Matches `struo query artifacts <target>`. Returns verb support, provider declaration shape, metadata bounds, and publication commands. Unknown versioned interfaces are preserved as data, never executed automatically.",
            input_schema: json!({"type": "object", "properties": {"target": {"type": "string"}}, "required": ["target"]}),
            example_return: r#"{"schema":"struo.artifact_contract.v1","target":"site","supported":true}"#,
        },
        ToolDefinition {
            name: "struo_export_artifacts",
            description: "Build and export a self-contained content-addressed artifact set.",
            long_description: "Requires `struo mcp --allow-run`. Matches `struo artifact export <target>`. Packages declared outputs using bounded streaming copies. Does not publish remotely or start compute. The output option selects the parent directory; the package directory is named by immutable root digest. config accepts KEY=VALUE configuration overrides.",
            input_schema: json!({"type": "object", "properties": {"target": {"type": "string"}, "output": {"type": "string"}, "config": {"type": "array", "items": {"type": "string"}}}, "required": ["target"]}),
            example_return: r#"{"schema":"struo.artifact_export.v1","directory":"/work/project/.struo/artifacts/<digest>"}"#,
        },
        ToolDefinition {
            name: "struo_publish_artifacts",
            description: "Explicitly publish exported artifacts through named infrastructure.",
            long_description: "Requires `struo mcp --allow-run` and authorization to publish to the selected infrastructure. Matches `struo artifact publish <target>`. Defaults to [infrastructure.artifacts]; provider overrides its name. local retains arbitrary artifact types. Check the selected provider's supported formats and retry guarantees before publishing or retrying. A cache hit never skips publication. Publishing does not run the published content. config accepts KEY=VALUE overrides; track is publication context, not content identity.",
            input_schema: json!({"type": "object", "properties": {"target": {"type": "string"}, "provider": {"type": "string"}, "track": {"type": "string"}, "config": {"type": "array", "items": {"type": "string"}}}, "required": ["target"]}),
            example_return: r#"{"schema":"struo.artifact_publication.v1","provider":"local","target":"site","url":"file:///work/project/.struo/artifacts/<digest>/"}"#,
        },
        ToolDefinition {
            name: "struo_query_workspace",
            description: "Return the configured workspace root, root manifest state, graph loading state, and next calls.",
            long_description: "Call this first when filesystem tools and the Struo server may have different working directories. The result identifies the exact workspace every other Struo tool uses, reports the target operating system, architecture, and ordered selection tokens, reports whether the root manifest exists, lists loaded packages and target count, preserves graph loading errors as data, and recommends the next discovery or validation call. The matching command-line operation is `struo query workspace --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"root\": \"/work/project\",\n  \"configuration\": {\n    \"os\": \"linux\",\n    \"arch\": \"aarch64\",\n    \"tokens\": [\"linux-arm64\", \"linux-aarch64\", \"linux\", \"arm64\", \"aarch64\", \"default\"]\n  },\n  \"root_manifest\": { \"path\": \"/work/project/struo.toml\", \"exists\": false },\n  \"target_count\": 0,\n  \"packages\": [],\n  \"empty\": true,\n  \"suggested_calls\": [\n    { \"tool\": \"struo_list_target_kinds\", \"arguments\": {}, \"reason\": \"Discover a target kind and starter for this empty workspace.\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_query_workflows",
            description: "List the workflows a repository offers: its triggers and loops.",
            long_description: "Reads only the root manifest, the manifest in `workflows/`, and the files they load, without walking the repository, loading the graph, or running build tools. Each record has an `id`, its `source` (`trigger` or `loop`), the `path` that declares it, the events it starts `on`, the JSON Schema of each input, and the `run` command that starts it. `source` and `id` together identify a record. Pass `at` to read the definitions from a commit. Pass `event` with `at` to add `started`, and a `reason` when it is false; the event's `revision` is the commit under test, and `at` is where the rules come from. A definition that cannot be read appears in `diagnostics`, so the list is complete only when `diagnostics` is empty. Loops in other folders still run, but are not listed. Matches `struo query workflows --at <rev> --event <path> --format json`.",
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "at": { "type": "string", "description": "Commit to read the definitions from. The working tree when omitted." },
                    "event": trigger_event_schema()
                },
                "dependentRequired": { "event": ["at"] }
            }),
            example_return: "{\n  \"schema\": \"struo.workflows.v1\",\n  \"definition_revision\": \"4be1c09d2a71e5f3c0b8d9a6e2f417c3b5d8a901\",\n  \"workflows\": [{\n    \"id\": \"workflows/fix-issue\",\n    \"source\": \"loop\",\n    \"path\": \"workflows/struo.star\",\n    \"on\": [],\n    \"inputs\": { \"issue\": { \"type\": \"object\" } },\n    \"run\": [\"struo\", \"run\", \"workflows/fix-issue\"]\n  }],\n  \"diagnostics\": []\n}",
        },
        ToolDefinition {
            name: "struo_list_triggers",
            description: "List root trigger declarations and their separately activated snapshot.",
            long_description: "Reads data-only root manifest metadata and activation state without loading the graph or evaluating project modules. Candidate declaration edits do not replace the activated contract. Matches `struo query triggers`.",
            input_schema: json!({ "type": "object", "properties": {} }),
            example_return: "{\"schema\":\"struo.triggers.v1\",\"triggers\":[],\"diagnostics\":[],\"activation\":null}",
        },
        ToolDefinition {
            name: "struo_validate_trigger",
            description: "Validate one data-only trigger declaration: its event, refs or ref patterns, and configured invocations.",
            long_description: "Validates `{ trigger: { id, on: { event, refs }, invoke: [{ target | affected, verb, configuration: { os, arch, tokens, platform?, flags? } }] } }` without graph loading or project-module evaluation. Platform configuration is explicit, including an empty tokens list when no additional tokens are needed. Optional `platform` names a platform and `flags` maps flag names to values, both declared in the root manifest and applied as `--config` values; they are checked when the trigger runs, not here. An invocation names one `target`, or sets `affected: true` with verb `test` to run the tests the change affects. This does not prove that a configured target exists or executes successfully. Matches `struo query validate-trigger --file <path>`; the CLI also accepts stdin.",
            input_schema: json!({
                "type": "object",
                "properties": { "trigger": trigger_schema() },
                "required": ["trigger"]
            }),
            example_return: "{\"valid\":true,\"diagnostics\":[]}",
        },
        ToolDefinition {
            name: "struo_edit_triggers",
            description: "Atomically create, replace, or delete root trigger declarations without activating them.",
            long_description: "Requires `struo mcp --allow-run`. Applies an ordered operation batch to the triggers in the root struo.toml or struo.star. An update replaces the complete declaration identified by id. A rejected batch leaves the manifest unchanged; no edit changes the activated snapshot. Matches `struo edit triggers --file <path>`; the CLI also accepts stdin.",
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
            example_return: "{\"applied\":true,\"changed\":true,\"path\":\"/work/project/struo.toml\"}",
        },
        ToolDefinition {
            name: "struo_activate_triggers",
            description: "Activate root trigger declarations from an exact committed definition revision.",
            long_description: "Requires `struo mcp --allow-run`. Replaces the activated snapshot separately from candidate edits, using declarations from the full source revision supplied by the caller. Activation is local state, not authenticated event provenance or external required-check authorization. Matches `struo edit activate-triggers --revision <full-sha>`.",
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
            description: "Simulate an event against one activated trigger without executing work.",
            long_description: "Matches the event and ref against the activated declaration's event and ref patterns and returns its target or affected-test, verb, and explicit configuration selections. This is data-only simulation, not authenticated source-host provenance, graph analysis, or status publication. Does not evaluate project modules. Matches `struo query trigger-plan <id> --file <event-path>`.",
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
            description: "Execute an activated trigger on the existing CI worker within one resource budget.",
            long_description: "Requires `struo mcp --allow-run`. Executes the activated exact configured invocations using the supplied local event document and the server's memory budget. The event does not authenticate origin or authorize privileges. The CI worker remains responsible for isolation, lifecycle, credentials, and external checks. No native webhook, controller, or status publication is created. A failed aggregate returns isError while retaining the structured result. Matches `struo run --trigger <id> --event <event-path>`.",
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
            long_description: "Returns the same record shape as `struo query targets --format json`: one entry per declared target with its canonical id, package, name, target kind, visibility rules, default dependencies, named dependency roles, and exposed verbs. The optional `kind` argument narrows results to one target kind. A target whose resolver needs a tool this host lacks, such as a platform SDK, stays listed with its `diagnostics` instead of failing the listing; any other loading failure still fails it. A target whose `target_compatible_with` tokens are inactive in the workspace configuration, or that depends on such a target, carries `incompatible` with the `unmet` tokens and, when inherited, the dependency chain `through` which it is incompatible.",
            input_schema: json!({
                "type": "object",
                "properties": {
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
            description: "Return the verbs (`build`, `lint`, `run`, `test`) a target exposes, with their output groups and required inputs.",
            long_description: "Returns the same record `struo query verbs <target> --format json` emits: the target's id and kind plus one entry per verb with its output groups (what running the verb produces) and required outputs (what it depends on having built).",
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
            description: "Return the typed contract for a target kind: attributes, dep edges, providers, verbs, source references, and runnable starters.",
            long_description: "Returns the target kind schema (the typed contract a target of that kind must match) as `struo query schema <kind> --format json` would. The record carries the target kind's documentation, attribute list with types and required, configurable, implemented, and allowed-value fields, expected dep providers, emitted providers, exposed verbs, required tools, external source concepts that can guide partial adoption, and a lightweight list of runnable starter examples. Attributes marked `implemented: false` are discoverable compatibility fields that validation rejects until their target kind gives them behavior. Use `struo_materialize_example` to create an unchanged starter without loading its contents into model context, or `struo_query_example` when the caller needs to inspect and adapt the files.",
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
            description: "Return the complete file bundle for one target kind starter example.",
            long_description: "Returns the same record as `struo query example <kind> <slug> [--starlark] --format json`: the selected example's slug, name, selection hint, and every file a caller can inspect or adapt. Text files use `contents`; binary files use `contents_base64`. Example descriptors are discovered through `struo_list_target_kinds` or `struo_query_schema`. For direct setup, prefer `struo_materialize_example`, which writes the bundle without sending large dependency payloads through model context.",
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
                    },
                    "starlark": {
                        "type": "boolean",
                        "default": false,
                        "description": "Return manifests as `struo.star` instead of `struo.toml`. Use it when the workspace declares its packages in `struo.star`."
                    }
                },
                "required": ["kind", "slug"]
            }),
            example_return: "{\n  \"slug\": \"library-minimal\",\n  \"name\": \"Minimal library\",\n  \"use_when\": \"...\",\n  \"files\": [\n    { \"path\": \"packages/core/struo.toml\", \"contents\": \"[[target]]\\nname = \\\"Core\\\"\\nkind = \\\"library\\\"\\n...\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_materialize_example",
            description: "Materialize a complete target kind starter directly inside the configured workspace.",
            long_description: "This collision-safe setup tool is available only when the server starts with `struo mcp --allow-run`. It copies the selected example without returning its file contents through model context. Existing files with identical contents are kept, making retries idempotent. If any path conflicts, Struo reports every conflict and writes nothing. A successful result includes created and unchanged paths, canonical targets, complete-workspace validation, and exact suggested tool calls for targets of the requested kind. With `starlark`, each `struo.toml` in the starter is written as the `struo.star` that declares the same targets. The matching command-line operation is `struo edit materialize-example <kind> <slug> --destination <dir> [--starlark]`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "description": "Target kind that owns the example."
                    },
                    "slug": {
                        "type": "string",
                        "description": "Example slug from `struo_list_target_kinds` or `struo_query_schema`."
                    },
                    "destination": {
                        "type": "string",
                        "default": "",
                        "description": "Workspace-relative destination directory. Use an empty string for the workspace root."
                    },
                    "starlark": {
                        "type": "boolean",
                        "default": false,
                        "description": "Write manifests as `struo.star` instead of `struo.toml`. Use it when the workspace declares its packages in `struo.star`."
                    }
                },
                "required": ["kind", "slug"]
            }),
            example_return: "{\n  \"materialized\": true,\n  \"kind\": \"library\",\n  \"slug\": \"library-minimal\",\n  \"destination\": \"\",\n  \"created_files\": [\"packages/core/struo.toml\", \"packages/core/src/core.txt\"],\n  \"unchanged_files\": [],\n  \"conflicts\": [],\n  \"targets\": [\n    { \"id\": \"packages/core/Core\", \"kind\": \"library\", \"verbs\": [\"build\"] }\n  ],\n  \"workspace_validation\": { \"valid\": true, \"target_count\": 1, \"diagnostics\": [] },\n  \"suggested_calls\": [\n    { \"tool\": \"struo_validate_workspace\", \"arguments\": {}, \"reason\": \"Confirm the complete workspace after any customization.\" },\n    { \"tool\": \"struo_build_target\", \"arguments\": { \"target\": \"packages/core/Core\" }, \"reason\": \"Build the materialized `library` target.\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_list_target_kinds",
            description: "List target kinds with their docs, external source references, and example slugs, optionally filtered by ecosystem or intent.",
            long_description: "Lightweight discovery entry point. Returns matching target kinds with documentation, external build-system concepts they can partially replace, and bundled starter examples. When the request names one or more ecosystems or runner families, include all of their names in the short `query` copied from the request. Struo combines those specific matches while ignoring generic intent words, which lets a harness discover every native test integration in a mixed repository with one call. Omit the query when the intent is unknown. Call `struo_query_schema` for the full contract of each chosen target kind. The matching command-line operation is `struo query target-kinds --query <text> --format json`.",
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
            description: "Return the complete project-module authoring contract, primitives, invariants, verb starters, and normalized result examples.",
            long_description: "Use this when no discovered target kind covers an external rule or plugin. The result contains the exact Starlark declaration helpers, schema invariants, implementation context fields, generic host-analysis and action primitives, module registration snippet, maintenance loop, and runnable generic, lint, and test starters with normalized result examples. A coding harness can use it to author and maintain a project-local target kind without waiting for a built-in integration. The matching command-line operation is `struo query module-contract --format json`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"language\": \"Starlark\",\n  \"registration\": \"[modules]\\npaths = [\\\"modules/*.star\\\"]\\n\",\n  \"schema_invariants\": [\"attr.default is optional schema documentation and must be a string...\"],\n  \"context_fields\": [\n    { \"signature\": \"ctx[\\\"attr\\\"]\", \"purpose\": \"Typed target attributes.\" }\n  ],\n  \"action_primitives\": [\n    { \"signature\": \"write_path(path, content)\", \"purpose\": \"Declare a portable file-writing action.\" },\n    { \"signature\": \"materialize_host_file(source, destination)\", \"purpose\": \"Snapshot a content-verified absolute host toolchain file into a workspace output.\" },\n    { \"signature\": \"materialize_host_tree(source, destination)\", \"purpose\": \"Snapshot a content-verified absolute host directory into a workspace output.\" }\n  ],\n  \"starter\": \"def _generated_text_impl(ctx): ...\",\n  \"lint_starter\": \"def _scripted_lint_impl(ctx): ...\",\n  \"lint_target_starter\": \"[[target]]\\nname = \\\"lint\\\"\\nkind = \\\"scripted_lint\\\"\\n...\",\n  \"lint_adapter_starter\": \"import argparse\\nimport json\\n...\",\n  \"normalized_lint_result_example\": {\n    \"schema\": \"struo.lint_results.v1\",\n    \"status\": \"completed\"\n  },\n  \"test_starter\": \"def _scripted_test_impl(ctx): ...\"\n}",
        },
        ToolDefinition {
            name: "struo_fetch_external_source",
            description: "Fetch bounded UTF-8 source code, metadata, or documentation from a public HTTPS address.",
            long_description: "Fetches an authoritative external rule, plugin, registry record, or build-system reference for a coding harness to inspect before generating a local Struo target kind. Only public HTTPS addresses are accepted, redirects are not followed, and response content is bounded to one mebibyte. The result includes the content, media type, digest, byte count, and truncation state. The matching command-line operation is `struo query external-source <url> --format json`.",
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
            description: "Validate a project-local Starlark module and return its target kind contracts before registration or execution.",
            long_description: "Reads one workspace-relative module file, evaluates it with the public Struo declarations and generic primitives, and returns either its discovered target kind schemas or a structured repair diagnostic. Use it after a harness writes or updates an external-rule adaptation and before registering targets that depend on it. The matching command-line operation is `struo query validate-module <path> --format json`.",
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
            description: "Return one resolved target with its sources, dependency roles, typed attributes, verbs, and providers.",
            long_description: "Returns the same `GraphTarget` record `struo_query_targets` emits, scoped to one target id. Includes default dependencies in `deps`, named roles in `dependency_edges`, typed attribute values, exposed verbs, emitted providers, and manifest diagnostics. Use this before editing a target to learn its current shape.",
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
            description: "List targets that expose Struo's generic test verb.",
            long_description: "Returns every target with a `test` verb, including its target kind, dependencies, runner type when the target kind exposes `struo_test_info`, labels, and normalized result path. Use this as the agent test discovery entry point before running or filtering tests.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "[\n  {\n    \"id\": \"tests/unit\",\n    \"kind\": \"test_suite\",\n    \"deps\": [],\n    \"runner\": \"unit\",\n    \"labels\": [\"fast\"],\n    \"results_path\": \".struo/out/tests/unit/test/test_results.json\"\n  }\n]",
        },
        ToolDefinition {
            name: "struo_query_affected_tests",
            description: "Return test targets likely affected by a set of changed workspace paths.",
            long_description: "Maps changed paths to test targets using graph relationships, declared inputs, and package ownership. A test is affected when a changed path belongs to the test target itself or to one of its declared dependencies. Declared source patterns are matched without requiring the changed file to still exist. An otherwise unowned path, including a package manifest, belongs to the nearest package and selects only that package's reverse dependency closure. The root manifest, configured graph modules, and paths outside every known package conservatively select every test. Selection does not depend on a particular test runner.",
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
            description: "Export a replayable test plan with complete discovery and input bindings.",
            long_description: "Returns a `struo.portable_test_plan.v1` document with selection reasons, stable batches, complete discovery inventories, and input/configuration bindings. Every exported plan can be replayed on a fresh worker using `struo test --plan <file> --batch <id>` without copying private state or reconstructing runner filters. Select targets with either target or changed_paths, never both. Plans always cover complete selected targets; choose batches at execution, not during export. Missing or stale discovery produces a whole-target fallback. Run targets completely with struo_run_tests, then query again for automatic file or case batches. Worker counts and placement are not part of batch identity. The matching command is `struo query test-plan --format json`.",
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
            description: "Run test targets by id, or run tests affected by changed workspace paths.",
            long_description: "Schedules selected test scopes through a shared local queue. Batches with longer historical uncached durations are queued first, and idle workers dynamically take the next batch. Explicit `target` or `targets` produce an exact plan; otherwise `changed_paths` drive conservative graph selection. With exactly one target, `test_unit` runs a stable unit returned by `struo_query_test_manifest` when the target kind declares filtering support. With exactly one target, `test_batch` reruns one batch ID from the target's current plan without splitting its fixture scope. It conflicts with `test_unit` and changed paths. Unknown or obsolete IDs fail before execution and suggest current batches. The matching command is `struo test <target> --test-batch <id> --format json`. `jobs` caps workers without changing plan or batch identity. Set `summary_only` for compact normalized totals without case-level records. The result's `plan` is the work that just executed. Its `next_plan` is recomputed after complete runs refresh discovery, so use that field to assess file or case batching for the next run. The result also includes actual schedule attempts and normalized test results. Failed tests are returned as normal tool content with `success: false` rather than a tool protocol error, so agents can inspect failures and iterate. The matching command-line operations are `struo test --changed-path <path> --jobs <count> --format json` and `struo test <target> --test-unit <unit> --format json`.",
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
            description: "Read normalized struo.test_results.v1 results for a target.",
            long_description: "Reads retained normalized results without graph evaluation, discovery updates, or execution, even if the current manifest is missing or broken. Set `summary_only` for totals without cases. Set `case` to an exact retained case id for struo.test_case_result.v1 evidence, and optionally `attempt` to a one-based producer attempt array position (defaults to the last element, not timestamp order). Positions are not schedule retries or durable cross-run ids; results_digest is the BLAKE3 digest of the same bytes read. Raw target status, case status, and the complete selected attempt object remain distinct, including unknown producer fields and statuses. target_artifacts stays separate with artifact_availability=not_checked; paths are inert and no attachments are read, fetched, or published. Rerun argv is only a whole-target suggestion using current configuration, not an exact-case or historical replay promise. Focused reads accept at most 16777216 raw file bytes and 1048576 compact logical projection JSON bytes, checked by counting serialization before materialization. These are not peak-memory or wire-envelope limits: CLI pretty printing and MCP's duplicated structured/text envelope can be larger. Focused failures return structured diagnostics with code, target, attribute, and repairs. `case` conflicts with `summary_only`; `attempt` requires `case` and must be positive. Matches `struo query test-results <target> --case <id> --attempt <position> --format json`. Without selectors the legacy full/summary views and their limits are unchanged.",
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
            description: "List stable test units discovered in a target's normalized results.",
            long_description: "Returns an immutable `struo.test_manifest.v1` projection of the target's current normalized test results and its target-kind-declared listing and filtering support. When no results exist, the manifest reports `whole_target_fallback` with no units; run the whole target once to refresh discovery. Unit identifiers can be passed to `struo_run_tests` only when `case_filtering` is `runner_args`. The matching command-line operation is `struo query test-manifest <target> --format json`.",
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
            description: "List persisted test batch attempts and measured durations.",
            long_description: "Returns actual schedule attempts recorded by `struo_run_tests` or `struo test --changed-path`. Each record connects a stable plan and batch to its local worker, status, cache state, timestamps, measured duration, and the estimate used for ordering. Use `target` to inspect one test target and `limit` to bound history. The matching command-line operation is `struo query test-attempts --target <target> --limit <count> --format json`.",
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
            description: "Inspect a retained reproducibility check without executing commands.",
            long_description: "Returns the same struo.verification.v1 record as `struo query verification <id> --format json`. Start a check with verify_reproducible on struo_build_target or struo_exec_script. The record separates execution status, artifact equality, and log equality, retains trial results and decoded artifact paths, and includes bounded file-level differences and explicit scope limitations. No divergence observed is not proof of reproducibility. Reports and artifacts are local workspace runtime state and are never published automatically.",
            input_schema: json!({ "type": "object", "properties": { "id": { "type": "string", "description": "Verification UUID returned by a completed check." } }, "required": ["id"] }),
            example_return: "{\n  \"schema\": \"struo.verification.v1\",\n  \"id\": \"019a0000-0000-7000-8000-000000000001\",\n  \"success\": true,\n  \"execution_succeeded\": true,\n  \"artifacts_match\": true,\n  \"logs_match\": false\n}",
        },
        ToolDefinition {
            name: "struo_query_evidence",
            description: "List durable evidence records, optionally filtered by subject.",
            long_description: "Returns the same record shape as `struo query evidence --format json`: durable action evidence captured after `struo exec`, `struo run`, `struo build`, `struo lint`, or `struo test`. Declared graph actions include an input fingerprint manifest whose categorized components explain which hashed source, dependency, toolchain, command, environment, or module input changed without exposing raw command or environment values. Other action types omit the optional manifest. Pass `subject` to filter to one command action, target, or target verb, such as `cli` or `cli:test`. The tool returns the newest five matching records by default; set `limit` from 1 through 100 when more or fewer are useful. The matching command-line option is `struo query evidence --limit <count>`. Evidence is historical provenance, not proof that inputs remain unchanged; run the relevant verb when a current result is required. Set `type` to `findings` to read recorded review findings instead. Findings are claims: `recorded_by` says who supplied them and `concluded_by` says who the recorder says reached them; never record findings to satisfy a check. Set `at` to a revision to group findings by subject and reviewer and report whether each group's newest applicable review is `fresh`, `stale` (with the changed paths when the reviewed commit is present), or `unknown` (with a reason); `stale` keeps only stale and unknown groups at `HEAD`, and `all` lists every record with its freshness. Grouped results report `groups_total`, so a short list never means everything else is fresh. The matching command-line options are `--type`, `--status`, `--concluded-by`, `--at`, `--stale`, and `--all`.",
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
            long_description: "Returns the runs of `loop` targets that `struo run <loop>` started here. Each run reports its loop, key, status (`running`, `waiting`, `needs_attention`, `nothing_to_change`, `passed`, `failed`, or `fenced`, when a changed definition replaced it), the reason, the latest commit, how many send-backs it used, and each step's status. Pass `target` to keep one loop's runs. Reading runs never advances them. The matching command-line operation is `struo query loop-runs --loop <loop> --limit <count> --format json`.",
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
            description: "Show what a loop run's steps accessed, attributed to step, attempt, and action.",
            long_description: "Returns the access records of one loop run: each secret a step read and each outbound request its proxy allowed or refused, attributed to the run, step, attempt, and action. Records never contain secret values or URL query strings, and a run keeps a bounded number of them; `dropped` counts records that did not fit. Pass `step` to keep one step's records. The matching command-line operation is `struo query loop-audit <run> --step <step> --format json`.",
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
            description: "Compute a deterministic, content-addressed digest of the whole graph.",
            long_description: "Returns the same record as `struo query graph-fingerprint --format json`: a single stable digest that folds in every target declaration, the resolved contents of every declared source file, the pinned Mise toolchain (`mise.toml` and `mise.lock` when present), and the root workspace manifest. The digest changes whenever any of those inputs change, so two identical checkouts on different machines produce the same digest. `components` lists the categorized `(category, label, digest)` triples behind the digest, mirroring per-action input fingerprints, so a caller can see which target, source, toolchain, or manifest input contributed. Categories default to all on; set `include_sources`, `include_toolchain`, or `include_manifest` to false to scope the digest, for example to compare only graph structure across checkouts. The matching command-line operation is `struo query graph-fingerprint [--no-sources --no-toolchain --no-manifest]`.",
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
                        "description": "Fold the root `struo.toml` manifest into the digest."
                    }
                }
            }),
            example_return: "{\n  \"schema\": \"struo.graph_fingerprint.v1\",\n  \"digest\": \"a046fc32a4c232b7320b4249d630ec5a4fef9ae8c3313a65754f33cc31375676\",\n  \"target_count\": 2,\n  \"source_count\": 1,\n  \"components\": [\n    { \"category\": \"target\", \"label\": \"pkg/lib\", \"digest\": \"1111111111111111111111111111111111111111111111111111111111111111\" },\n    { \"category\": \"source\", \"label\": \"pkg/lib.rs\", \"digest\": \"2222222222222222222222222222222222222222222221111111111111111111\" },\n    { \"category\": \"toolchain\", \"label\": \"mise.toml\", \"digest\": \"3333333333333333333333333333333333333333333333333333333333333333\" }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_export_graph_repro",
            description: "Export a redacted reproduction of the workspace's native projects and draft an issue to report a graph problem.",
            long_description: "Requires `struo mcp --allow-run`. Matches `struo query graph-repro --format json`. Use it when a native project's graph fails to load or disagrees with what the native build system builds, instead of changing the project to work around Struo. Writes `.struo/graph-repro`, replacing only the files of an earlier export there, and shares nothing. `workspace/` mirrors every native project: files matching the native project's declared manifests, and committed toolchain facts with their sidecars, keep their contents, sources a resolver reads keep only the lines it reads, such as import declarations, and every other file becomes an empty placeholder at the same path, so globs and resolvers see the same tree without implementation code. `repro.json` records the Struo version, host platform, the loaded graph with absolute workspace and home paths replaced by `$WORKSPACE` and `$HOME`, diagnostics, and the loading error when there is one. Credentials in copied URLs and values of environment attributes are replaced with `<redacted>`. `ISSUE.md` drafts an issue from those facts alone, and `graph-repro.tar.gz` packs the export to attach to it. The result's `issue` gives the repository, title, body file, and a prefilled link. Ask the user to review the copied and reduced files and `repro.json` before opening the issue, and to attach the archive in the browser.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"schema\": \"struo.graph_repro_export.v1\",\n  \"directory\": \"/work/project/.struo/graph-repro\",\n  \"archive\": \"/work/project/.struo/graph-repro/graph-repro.tar.gz\",\n  \"copied\": [\"project.lock\", \"project.native\"],\n  \"redacted_count\": 42,\n  \"target_count\": null,\n  \"load_error\": \"loading graph: target kind resolver failed for `native`\",\n  \"issue\": {\n    \"repository\": \"tuist/struo\",\n    \"title\": \"Native graph fails to load: native\",\n    \"body_path\": \"/work/project/.struo/graph-repro/ISSUE.md\",\n    \"url\": \"https://github.com/tuist/struo/issues/new?title=...\"\n  }\n}",
        },
        ToolDefinition {
            name: "struo_query_toolchain_facts",
            description: "Report whether each toolchain instance's committed facts are valid.",
            long_description: "Matches `struo query toolchain-facts [instance]`. Reads the root `[toolchains.<name>]` instances and their committed facts files without running any toolchain. Each instance is `valid`, `missing`, `stale` or `unsupported`; invalid ones carry a diagnostic `code`, `message` and `repairs`, such as the refresh command to run on a machine with the toolchain. `ok` is false when any instance is not valid. The family's record schema is not checked here; only the target kind that reads a record knows which schemas it accepts.",
            input_schema: json!({"type": "object", "properties": {"instance": {"type": "string"}}}),
            example_return: "{\n  \"schema\": \"struo.toolchain_facts.v1\",\n  \"ok\": false,\n  \"instances\": [\n    {\"instance\": {\"name\": \"compiler-12\", \"family\": \"example-compiler\"}, \"state\": \"stale\", \"code\": \"toolchain_facts_stale\", \"repairs\": [\"run `struo edit refresh-toolchain-facts compiler-12` on a machine with the toolchain\"]}\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_check_toolchain_facts",
            description: "Measure installed toolchains again and compare them with their committed facts, writing nothing.",
            long_description: "Matches `struo query check-toolchain-facts [instance] [--executor NAME]...`. Measures each installation on two sources with different image identities, bypassing every cache, evaluates its family's producer on both, and writes nothing. `executors` names up to two infrastructures whose executors Struo supervises; the host Struo runs on is the other source when fewer are named. Each instance reports both sources' places, image identities and record digests under `sources`. It fails with `toolchain_facts_unverifiable` when no two eligible sources have different identities, `toolchain_facts_disagree` when their records differ, and `toolchain_facts_stale` when the record they agree on differs from the committed one.",
            input_schema: json!({"type": "object", "properties": {
                "instance": {"type": "string"},
                "executors": {"type": "array", "items": {"type": "string"}, "maxItems": 2}
            }}),
            example_return: "{\"ok\": false, \"instances\": [{\"instance\": \"compiler-12\", \"outcome\": \"failed\", \"code\": \"toolchain_facts_stale\", \"sources\": [{\"place\": \"a worker of infrastructure `pool`\", \"identity\": \"image sha256:...\", \"digest\": \"sha256:...\"}, {\"place\": \"this host\", \"identity\": \"host ...\", \"digest\": \"sha256:...\"}]}]}",
        },
        ToolDefinition {
            name: "struo_refresh_toolchain_facts",
            description: "Regenerate and commit the facts files of toolchain instances.",
            long_description: "Requires `struo mcp --allow-run`. Matches `struo edit refresh-toolchain-facts [instance...]`. Measures each installation, evaluates its family's producer, and commits each instance's record and sidecars atomically and independently, reporting `committed`, `unchanged` or `failed` per instance. Rerunning after a lost response is safe. A concurrent edit of the facts file or of the instance in `struo.toml` fails with `toolchain_facts_conflict` and leaves the files untouched. `executors` names an infrastructure whose executor measures the installation on one of its workers, so a machine without the toolchain can refresh it; it defaults to the host Struo runs on. An executor whose commands Struo does not supervise fails with `toolchain_guard_unavailable`. `verify` measures and produces on two sources with different image identities, bypassing caches, and commits only when both records agree: the named executor and this host, or two named executors. It reports both sources under `sources`, and fails with `toolchain_facts_unverifiable` or `toolchain_facts_disagree` without writing.",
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
            description: "Pin the dependencies of every project in the workspace under struo.lock.",
            long_description: "Requires `struo mcp --allow-run`. Matches `struo lock [--check] [--update [NAME[@VERSION]...]]`. Without arguments it keeps every pin the manifests still accept, adds missing ones and removes unused ones. `update` moves the packages named in `packages`, or every package when none is named, to the newest versions the manifests accept. `check` writes nothing and reports `ok: false` when a file is out of date. Call it when a build fails with `lock.stale`.",
            input_schema: json!({"type": "object", "properties": {
                "update": {"type": "boolean"},
                "check": {"type": "boolean"},
                "packages": {"type": "array", "items": {"type": "string"}}
            }}),
            example_return: "{\n  \"schema\": \"struo.lock.v1\",\n  \"ok\": true,\n  \"projects\": [\n    {\"path\": \"struo.lock/crates\", \"changed\": true, \"packages\": 12, \"changes\": [{\"name\": \"crates/serde\", \"from\": [\"1.0.219\"], \"to\": [\"1.0.228\"]}], \"notes\": []}\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_edit_toolchain",
            description: "Add, change or remove one toolchain instance in the root struo.toml or struo.star.",
            long_description: "Requires `struo mcp --allow-run`. Matches `struo edit toolchain <instance>`. Fields left out keep their value; `select`, `platforms` and `components` replace the whole value. `clear_components` removes `components` so the family's defaults apply, and `remove` deletes the instance. The result is validated with the rules that load the manifest; on failure the file is untouched and `diagnostics` explain the repair.",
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
            example_return: "{\"ok\": true, \"applied\": true, \"changed\": true, \"path\": \"/work/project/struo.toml\"}",
        },
        ToolDefinition {
            name: "struo_validate_script",
            description: "Parse and validate an annotated script's cache contract.",
            long_description: "Reads a workspace-relative script, validates its shebang and `struo` directives, and returns the parsed runtime, inputs, outputs, dependency scripts, fingerprints, environment names, working directory, remote policy, and output symlink policy. Put singular directives with quoted values directly after the shebang, for example `# struo input \"input.txt\"` and `# struo output \"output.txt\"`. Plural names, colon syntax, and unquoted paths are invalid. Invalid contracts return `{ valid: false, diagnostics: [...] }`, so callers can repair directive typos before execution. The matching command-line operation is `struo query script <path>`.",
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
            description: "Execute a validated annotated script through Struo's action cache.",
            long_description: "Opt-in tool exposed only when the Model Context Protocol server starts with `struo mcp --allow-run`. Validates the script contract before running the same path as `struo exec --script`, materializes declared outputs, and returns captured streams, exit status, action digest, cache hit or miss state, and matching evidence. Invoke it twice with unchanged declared inputs to verify cache reuse. Set verify_reproducible to run `struo exec --verify-reproducible --script` instead: two private workspace trials rerun script dependencies and fingerprints with initially empty local Struo caches and return struo.verification.v1 directly. The check retains both trials, compares artifacts separately from logs, and does not replace workspace outputs. Host tool caches, absolute paths, network services, and external side effects are not isolated; authorize repeated execution before using it.",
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
            description: "Build a target by running its generic `build` verb.",
            long_description: "This tool is available only when the server starts with `struo mcp --allow-run`. It behaves like `struo build <target> --format json`, including dependency traversal, target actions, cache policy, and output groups. Because cache identity follows declared content rather than workspace history, a first build in a new workspace can reuse an equivalent action produced elsewhere. The result includes the exit status, command diagnostics under `stderr`, and bounded declared action logs under `captured_stdout` and `captured_stderr`. A captured field is null when the target did not declare that log. A failed build is returned as normal tool content with `success: false` so agents can inspect diagnostics. Set verify_reproducible to run `struo build --verify-reproducible <target>` instead and return struo.verification.v1 directly. It runs the dependency closure in each of two private workspace trials with initially empty local Struo caches, retains both results, compares artifacts separately from logs, and leaves workspace outputs untouched. Host tool caches, absolute paths, network services, and external side effects are not isolated.",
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
            description: "Run a target's lint verb and return normalized findings.",
            long_description: "This tool is available only when the server starts with `struo mcp --allow-run`. It behaves like `struo lint <target> --format json`: analyzer output is cached in Static Analysis Results Interchange Format, then projected into the tool-neutral `struo.lint_results.v1` record. The command reports failure when warning or error findings exist, while still returning the complete finding list for repair. Native analyzer configuration remains authoritative.",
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
            description: "Run scripted graph actions in a private validation sandbox.",
            long_description: "Runs the same declared action analysis used by the graph, bypasses the action cache, inventories private and real-workspace filesystem changes, and returns structured input and output repairs. The matching command-line operation is `struo query validate-actions <target> --verb <name>`. This tool requires `struo mcp --allow-run` because it executes commands. On Linux (x86-64 and arm64) and macOS the probe also traces file reads: each undeclared workspace file the action tried to read becomes an `undeclared_read` diagnostic, and the probe stages it and reruns, so one call reports every undeclared read the action makes before it succeeds. Linux observes reads with ptrace; macOS stages the workspace's undeclared files into the private workspace, denies reads of them with Seatbelt, and collects the denials from the unified log. On Linux each action lists the files it read outside the workspace as `host_reads`. On macOS the trace's Seatbelt sandbox cannot nest, so a command that applies its own sandbox fails; the report then lists a limitation that says so. When the probe cannot trace reads, the action reports a `trace_unavailable` diagnostic and is not valid, because undeclared reads may be missing. Declared inputs that were never read are not reported, and reads that another process makes on the action's behalf, such as a daemon reached over a socket, are not observed; a socket connection is reported as a limitation.",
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
            description: "Run a target by executing its generic `run` verb.",
            long_description: "This tool is available only when the server starts with `struo mcp --allow-run`. It behaves like `struo run <target> --format json`, including prerequisite build outputs declared by the target's `run` verb. Argument interpretation is target-kind-specific, so inspect the target-kind schema before supplying `arguments`. Set `visible` to request a visible interface when the target kind supports one. Uncacheable actions run again instead of replaying an action-cache hit. The result includes command diagnostics under `stderr` and up to 64 kibibytes of each declared `stdout.log` or `stderr.log` output under `captured_stdout` and `captured_stderr`, so an agent can verify ordinary command output without a separate filesystem read. A captured field is null when the target did not declare that log.",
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
            description: "Start a target in a persisted runtime session and return its session id.",
            long_description: "This tool is available only when the server starts with `struo mcp --allow-run`. It starts the target, saves its standard output and standard error under `.struo/runtime/<session_id>/`, and returns immediately with the session record. Use the status, logs, and stop tools to follow the process.",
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
            description: "Return the latest persisted status for a runtime session.",
            long_description: "Reads `.struo/runtime/<session_id>/session.json` and returns the latest status. Status values include `starting`, `running`, `stopping`, `stopped`, `exited`, and `failed`.",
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
            description: "Read standard output or standard error records for a runtime session.",
            long_description: "Reads persisted line-oriented standard output and standard error records from a runtime session. Pass `source` to restrict the result to `stdout` or `stderr`, and pass a previous `cursor` to read only newer records.",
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
            description: "Request that a runtime session stop.",
            long_description: "Requests that the process stop and updates the session status as the request is handled.",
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
            description: "Validate the complete workspace graph before execution.",
            long_description: "Loads every manifest and target kind schema, then checks target attributes, target-valued attribute references, duplicate target identifiers, missing dependencies, dependency visibility, dependency provider compatibility, source patterns, and dependency cycles. Returns stable diagnostics with target and attribute scope plus suggested repairs. Call this after materializing a starter or applying edits and before build, run, or test. The matching command-line operation is `struo query validate-workspace`.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            example_return: "{\n  \"valid\": false,\n  \"target_count\": 1,\n  \"diagnostics\": [\n    {\n      \"code\": \"missing_dependency\",\n      \"message\": \"target `apps/service/Service` depends on missing target `packages/core/Core`\",\n      \"target\": \"apps/service/Service\",\n      \"attribute\": \"deps\",\n      \"repairs\": [\"Declare target `packages/core/Core` or remove it from `deps`\"]\n    }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_validate_target",
            description: "Validate a proposed `[[target]]` table against its target kind schema. Returns structured diagnostics instead of prose.",
            long_description: "Schema-only validation: checks that the target declares a known target kind, every named dependency role is declared by that kind, every required attribute is present, every declared attribute is known and has the declared type, and the target name is well-formed. The check is local; it does not resolve dependency references or read other manifests. Returns `{ valid: true }` on success or `{ valid: false, diagnostics: [...] }` where each diagnostic carries a stable `code`, the offending `target` id, the offending `attribute` when applicable, and `repairs` an agent can apply.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "object",
                        "description": "Raw `[[target]]` table shape with `name`, `kind`, optional `deps`, `dependencies`, `srcs`, and `attrs`."
                    }
                },
                "required": ["target"]
            }),
            example_return: "{\n  \"valid\": false,\n  \"diagnostics\": [\n    {\n      \"code\": \"missing_required_attr\",\n      \"message\": \"target kind `library` requires attribute `visibility`\",\n      \"target\": \"Core\",\n      \"attribute\": \"visibility\"\n    }\n  ]\n}",
        },
        ToolDefinition {
            name: "struo_apply_edit",
            description: "Apply a batch of `create` / `update` / `delete` operations to one package manifest atomically.",
            long_description: "Edits the package's `struo.toml` or `struo.star` and applies the operations only if every operation succeeds. A package without a manifest gets a `struo.star` when the workspace root has one, otherwise a `struo.toml`. In `struo.star`, only the arguments that change are rewritten, so `glob()`, `select()`, and other expressions in untouched arguments stay; a target declared by a macro or loop is refused with `declared_indirectly`, and the caller edits the file directly. Returns `{ applied: true, changed: <bool>, path: <manifest path> }` on success. `changed` is false when the requested state already exists, in which case no manifest is written. Returns `{ applied: false, diagnostics: [...] }` with the structured diagnostic shape used by `struo_validate_target` when the edit is invalid. A failed batch leaves the original file unchanged.",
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
            example_return: "{\n  \"applied\": true,\n  \"changed\": true,\n  \"path\": \"packages/core/struo.toml\"\n}",
        },
    ]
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
