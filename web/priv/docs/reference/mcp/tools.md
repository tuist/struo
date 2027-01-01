# Model Context Protocol Tools

The tools that [`struo mcp`](/reference/cli/mcp) gives a coding agent over the [Model Context Protocol](https://modelcontextprotocol.io/), each with its input schema and an example result. Tools that need `--allow-run` stay hidden until you start the server with it. [Model Context Protocol](/reference/mcp/) describes how results and errors are wrapped.

## `struo_query_artifacts`

Show whether a target can export artifacts, and how, without building it.

Returns whether the target supports exporting, the shape of what it declares, the size limits for metadata, and the commands that publish it. Interfaces with a version Struo does not know are returned as data and never run. Matches `struo query artifacts <target>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string"
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"schema":"struo.artifact_contract.v1","target":"site","supported":true}
```

## `struo_export_artifacts`

Build a target and export its artifacts to a local directory.

Requires `struo mcp --allow-run`. Copies the declared outputs into a self-contained package directory named by the digest of its contents. Does not publish anything or start remote compute; use `struo_publish_artifacts` to publish. `output` selects the parent directory. `config` takes `KEY=VALUE` configuration overrides. Matches `struo artifact export <target>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string"
    },
    "output": {
      "type": "string"
    },
    "config": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"schema":"struo.artifact_export.v1","directory":"/work/project/.struo/artifacts/<digest>"}
```

## `struo_publish_artifacts`

Publish a target's artifacts through an infrastructure provider.

Requires `struo mcp --allow-run` and authorization to publish to the selected infrastructure. Publishes to the provider in `use_infrastructure(artifacts = ...)` unless `provider` names another; `local` keeps artifacts of any type on this computer. Check the provider's supported formats and retry guarantees before publishing or retrying. A cache hit never skips publication. Publishing does not run the published content. `track` labels the publication and does not change the digest of the content. `config` takes `KEY=VALUE` configuration overrides. Matches `struo artifact publish <target>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string"
    },
    "provider": {
      "type": "string"
    },
    "track": {
      "type": "string"
    },
    "config": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"schema":"struo.artifact_publication.v1","provider":"local","target":"site","url":"file:///work/project/.struo/artifacts/<digest>/"}
```

## `struo_search_docs`

Search the offline documentation for this version of Struo.

Enter a question or keywords (up to 256 characters) to find features, commands, flags and MCP tools. Returns up to ten matches with excerpts, ranked by title, heading and text. Pass a match's id to `struo_read_docs`. Matches `struo query docs "remote cache"`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "query": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "query"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"matches":[{"id":"reference/cli/build","title":"struo build","excerpt":"Build a target."}]}
```

## `struo_read_docs`

Read a bundled Struo documentation page or section as Markdown.

Pass an id from `struo_search_docs`, including its #heading for a single section. Omit the suffix for the full page. Matches `struo query docs --page reference/cli/build`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "page": {
      "type": "string",
      "minLength": 1
    }
  },
  "required": [
    "page"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"id":"reference/cli/build#synopsis","markdown":"## Synopsis\n\n```text\nstruo build [OPTIONS] [TARGET]\n```\n\n"}
```

## `struo_query_workspace`

Show which workspace Struo uses, whether its graph loads, and which tools to call next.

Call this first when filesystem tools and the Struo server may have different working directories. Every other Struo tool uses the workspace in `root`. The result also gives the target operating system and architecture, the tokens that `select()` matches in order, whether the root `struo.star` exists, the packages, and the number of targets. An error while loading the graph is part of the result and does not fail the call. Matches `struo query workspace --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {},
  "additionalProperties": false
}
```

**Example return**

```json
{
  "root": "/work/project",
  "configuration": {
    "os": "linux",
    "arch": "aarch64",
    "tokens": ["linux-arm64", "linux-aarch64", "linux", "arm64", "aarch64", "default"]
  },
  "root_manifest": { "path": "/work/project/struo.star", "exists": false },
  "target_count": 0,
  "packages": [],
  "empty": true,
  "suggested_calls": [
    { "tool": "struo_list_target_kinds", "arguments": {}, "reason": "Discover a target kind and starter for this empty workspace." }
  ]
}
```

## `struo_query_workflows`

List the workflows a repository offers: its triggers and loops.

Reads only the root `struo.star` and the files it loads, without walking the repository, loading the graph, or running build tools. Each record has an `id`, its `source` (`trigger` or `loop`), the `path` that declares it, the events it starts `on`, the JSON Schema of each input, and the `run` command that starts it. `source` and `id` together identify a record. Pass `at` to read the definitions from a commit. Pass `event` with `at` to add `started`, and a `reason` when it is false; the event's `revision` is the commit under test, and `at` is where the rules come from. A definition that cannot be read appears in `diagnostics`, so the list is complete only when `diagnostics` is empty. Matches `struo query workflows --at <rev> --event <path> --format json`.

**Input schema**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "at": {
      "type": "string",
      "description": "Commit to read the definitions from. The working tree when omitted."
    },
    "event": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "event": {
          "type": "string",
          "enum": [
            "vcs.ref_changed",
            "vcs.change_proposed",
            "schedule",
            "manual"
          ]
        },
        "ref": {
          "type": "string",
          "minLength": 1,
          "description": "Exact fully qualified ref the event is about: the pushed ref, or a change request's target branch."
        },
        "revision": {
          "type": "string",
          "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$"
        },
        "base": {
          "type": "string",
          "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$",
          "description": "Full commit the change starts from, used by affected invocations."
        }
      },
      "required": [
        "event",
        "ref",
        "revision"
      ]
    }
  },
  "dependentRequired": {
    "event": [
      "at"
    ]
  }
}
```

**Example return**

```json
{
  "schema": "struo.workflows.v1",
  "definition_revision": "4be1c09d2a71e5f3c0b8d9a6e2f417c3b5d8a901",
  "workflows": [{
    "id": "workflows/fix-issue",
    "source": "loop",
    "path": "struo.star",
    "on": [],
    "inputs": { "issue": { "type": "object" } },
    "run": ["struo", "run", "workflows/fix-issue"]
  }],
  "diagnostics": []
}
```

## `struo_list_triggers`

List the triggers in the root struo.star and the ones in effect.

`triggers` lists what `struo.star` declares now, and `activation` holds the triggers in effect. Editing `struo.star` does not change `activation`; `struo_activate_triggers` does. Does not load the graph or evaluate project modules. Matches `struo query triggers`.

**Input schema**

```json
{
  "type": "object",
  "properties": {},
  "additionalProperties": false
}
```

**Example return**

```json
{"schema":"struo.triggers.v1","triggers":[],"diagnostics":[],"activation":null}
```

## `struo_validate_trigger`

Check one proposed trigger: its event, its refs or ref patterns, and what it runs.

Takes `{ trigger: { id, on: { event, refs }, invoke: [{ target | affected, verb, configuration: { os, arch, tokens, platform?, flags? } }] } }`. Each entry of `invoke` names one `target`, or sets `affected: true` with the verb `test` to run the tests the change affects. Always give `os`, `arch`, and `tokens`; use an empty list when no extra tokens are needed. `platform` names a platform and `flags` maps flag names to values. The root `struo.star` declares both, and they apply as `--config` values. They are checked when the trigger runs, not here. Does not load the graph or evaluate project modules, so a valid trigger can still name a target that does not exist or fails. Matches `struo query validate-trigger --file <path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "trigger": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "pattern": "^[A-Za-z0-9][A-Za-z0-9_-]*$"
        },
        "on": {
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "event": {
              "type": "string",
              "enum": [
                "vcs.ref_changed",
                "vcs.change_proposed",
                "schedule",
                "manual"
              ]
            },
            "refs": {
              "type": "array",
              "minItems": 1,
              "uniqueItems": true,
              "items": {
                "type": "string",
                "minLength": 1,
                "description": "Fully qualified ref, such as refs/heads/main, or a pattern: `*` matches within one segment, a `**` segment matches any number, such as refs/heads/release/* or refs/tags/**."
              }
            }
          },
          "required": [
            "event",
            "refs"
          ]
        },
        "invoke": {
          "type": "array",
          "minItems": 1,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
              "target": {
                "type": "string",
                "minLength": 1,
                "description": "Exact canonical workspace-relative target id. Omit when affected is true."
              },
              "affected": {
                "type": "boolean",
                "description": "Run the tests the change from the observation's base to its revision affects, instead of one target. Requires verb test. Without a base, every test runs."
              },
              "verb": {
                "type": "string",
                "enum": [
                  "build",
                  "test",
                  "run"
                ]
              },
              "configuration": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                  "os": {
                    "type": "string",
                    "minLength": 1
                  },
                  "arch": {
                    "type": "string",
                    "minLength": 1
                  },
                  "tokens": {
                    "type": "array",
                    "uniqueItems": true,
                    "items": {
                      "type": "string",
                      "minLength": 1
                    }
                  },
                  "platform": {
                    "type": "string",
                    "minLength": 1,
                    "description": "A platform the root manifest declares, applied as --config platform=<name>. Its os and arch must match."
                  },
                  "flags": {
                    "type": "object",
                    "patternProperties": {
                      "^[^=]+$": {
                        "type": "string",
                        "minLength": 1
                      }
                    },
                    "additionalProperties": false,
                    "description": "Values for flags the root manifest declares, applied as --config <flag>=<value>."
                  }
                },
                "required": [
                  "os",
                  "arch",
                  "tokens"
                ]
              }
            },
            "required": [
              "verb",
              "configuration"
            ]
          }
        }
      },
      "required": [
        "id",
        "on",
        "invoke"
      ]
    }
  },
  "required": [
    "trigger"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"valid":true,"diagnostics":[]}
```

## `struo_edit_triggers`

Create, replace, or delete triggers in the root struo.star without activating them.

Requires `struo mcp --allow-run`. Applies the operations in order, either all or none. An `update` replaces the whole trigger with that `id`. The triggers in effect stay as they are until you call `struo_activate_triggers`. Matches `struo edit triggers --file <path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "operations": {
      "type": "array",
      "items": {
        "oneOf": [
          {
            "type": "object",
            "additionalProperties": false,
            "properties": {
              "op": {
                "type": "string",
                "const": "create"
              },
              "trigger": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                  "id": {
                    "type": "string",
                    "pattern": "^[A-Za-z0-9][A-Za-z0-9_-]*$"
                  },
                  "on": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                      "event": {
                        "type": "string",
                        "enum": [
                          "vcs.ref_changed",
                          "vcs.change_proposed",
                          "schedule",
                          "manual"
                        ]
                      },
                      "refs": {
                        "type": "array",
                        "minItems": 1,
                        "uniqueItems": true,
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "description": "Fully qualified ref, such as refs/heads/main, or a pattern: `*` matches within one segment, a `**` segment matches any number, such as refs/heads/release/* or refs/tags/**."
                        }
                      }
                    },
                    "required": [
                      "event",
                      "refs"
                    ]
                  },
                  "invoke": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                      "type": "object",
                      "additionalProperties": false,
                      "properties": {
                        "target": {
                          "type": "string",
                          "minLength": 1,
                          "description": "Exact canonical workspace-relative target id. Omit when affected is true."
                        },
                        "affected": {
                          "type": "boolean",
                          "description": "Run the tests the change from the observation's base to its revision affects, instead of one target. Requires verb test. Without a base, every test runs."
                        },
                        "verb": {
                          "type": "string",
                          "enum": [
                            "build",
                            "test",
                            "run"
                          ]
                        },
                        "configuration": {
                          "type": "object",
                          "additionalProperties": false,
                          "properties": {
                            "os": {
                              "type": "string",
                              "minLength": 1
                            },
                            "arch": {
                              "type": "string",
                              "minLength": 1
                            },
                            "tokens": {
                              "type": "array",
                              "uniqueItems": true,
                              "items": {
                                "type": "string",
                                "minLength": 1
                              }
                            },
                            "platform": {
                              "type": "string",
                              "minLength": 1,
                              "description": "A platform the root manifest declares, applied as --config platform=<name>. Its os and arch must match."
                            },
                            "flags": {
                              "type": "object",
                              "patternProperties": {
                                "^[^=]+$": {
                                  "type": "string",
                                  "minLength": 1
                                }
                              },
                              "additionalProperties": false,
                              "description": "Values for flags the root manifest declares, applied as --config <flag>=<value>."
                            }
                          },
                          "required": [
                            "os",
                            "arch",
                            "tokens"
                          ]
                        }
                      },
                      "required": [
                        "verb",
                        "configuration"
                      ]
                    }
                  }
                },
                "required": [
                  "id",
                  "on",
                  "invoke"
                ]
              }
            },
            "required": [
              "op",
              "trigger"
            ]
          },
          {
            "type": "object",
            "additionalProperties": false,
            "properties": {
              "op": {
                "type": "string",
                "const": "update"
              },
              "id": {
                "type": "string"
              },
              "trigger": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                  "id": {
                    "type": "string",
                    "pattern": "^[A-Za-z0-9][A-Za-z0-9_-]*$"
                  },
                  "on": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                      "event": {
                        "type": "string",
                        "enum": [
                          "vcs.ref_changed",
                          "vcs.change_proposed",
                          "schedule",
                          "manual"
                        ]
                      },
                      "refs": {
                        "type": "array",
                        "minItems": 1,
                        "uniqueItems": true,
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "description": "Fully qualified ref, such as refs/heads/main, or a pattern: `*` matches within one segment, a `**` segment matches any number, such as refs/heads/release/* or refs/tags/**."
                        }
                      }
                    },
                    "required": [
                      "event",
                      "refs"
                    ]
                  },
                  "invoke": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                      "type": "object",
                      "additionalProperties": false,
                      "properties": {
                        "target": {
                          "type": "string",
                          "minLength": 1,
                          "description": "Exact canonical workspace-relative target id. Omit when affected is true."
                        },
                        "affected": {
                          "type": "boolean",
                          "description": "Run the tests the change from the observation's base to its revision affects, instead of one target. Requires verb test. Without a base, every test runs."
                        },
                        "verb": {
                          "type": "string",
                          "enum": [
                            "build",
                            "test",
                            "run"
                          ]
                        },
                        "configuration": {
                          "type": "object",
                          "additionalProperties": false,
                          "properties": {
                            "os": {
                              "type": "string",
                              "minLength": 1
                            },
                            "arch": {
                              "type": "string",
                              "minLength": 1
                            },
                            "tokens": {
                              "type": "array",
                              "uniqueItems": true,
                              "items": {
                                "type": "string",
                                "minLength": 1
                              }
                            },
                            "platform": {
                              "type": "string",
                              "minLength": 1,
                              "description": "A platform the root manifest declares, applied as --config platform=<name>. Its os and arch must match."
                            },
                            "flags": {
                              "type": "object",
                              "patternProperties": {
                                "^[^=]+$": {
                                  "type": "string",
                                  "minLength": 1
                                }
                              },
                              "additionalProperties": false,
                              "description": "Values for flags the root manifest declares, applied as --config <flag>=<value>."
                            }
                          },
                          "required": [
                            "os",
                            "arch",
                            "tokens"
                          ]
                        }
                      },
                      "required": [
                        "verb",
                        "configuration"
                      ]
                    }
                  }
                },
                "required": [
                  "id",
                  "on",
                  "invoke"
                ]
              }
            },
            "required": [
              "op",
              "id",
              "trigger"
            ]
          },
          {
            "type": "object",
            "additionalProperties": false,
            "properties": {
              "op": {
                "type": "string",
                "const": "delete"
              },
              "id": {
                "type": "string"
              }
            },
            "required": [
              "op",
              "id"
            ]
          }
        ]
      }
    }
  },
  "required": [
    "operations"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"applied":true,"changed":true,"path":"/work/project/struo.star"}
```

## `struo_activate_triggers`

Put the triggers of a commit into effect.

Requires `struo mcp --allow-run`. Replaces the triggers in effect with the ones that `struo.star` declares at `revision`, a full commit hash. Edits that are not committed have no effect. The activation is local to this workspace. It does not prove where an event came from or authorize a required check on the code host. Matches `struo edit activate-triggers --revision <full-sha>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "revision": {
      "type": "string",
      "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$"
    }
  },
  "required": [
    "revision"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"activated":true}
```

## `struo_plan_trigger`

Show what an activated trigger would run for an event, without running it.

Compares the event and ref with the trigger's event and ref patterns, and returns the targets or affected tests it selects, with their verbs and configurations. Does not load the graph, evaluate project modules, verify where the event came from, or publish a status. To run the trigger, call `struo_run_trigger`. Matches `struo query trigger-plan <id> --file <event-path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "event": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "event": {
          "type": "string",
          "enum": [
            "vcs.ref_changed",
            "vcs.change_proposed",
            "schedule",
            "manual"
          ]
        },
        "ref": {
          "type": "string",
          "minLength": 1,
          "description": "Exact fully qualified ref the event is about: the pushed ref, or a change request's target branch."
        },
        "revision": {
          "type": "string",
          "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$"
        },
        "base": {
          "type": "string",
          "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$",
          "description": "Full commit the change starts from, used by affected invocations."
        }
      },
      "required": [
        "event",
        "ref",
        "revision"
      ]
    }
  },
  "required": [
    "id",
    "event"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"schema":"struo.trigger_selection.v1","mode":"simulation","contract_generation":"019b0000-0000-7000-8000-000000000000","definition_revision":"0123456789012345678901234567890123456789","observation":{"event":"vcs.ref_changed","ref":"refs/heads/main","revision":"0123456789012345678901234567890123456789"},"trigger":{"id":"verify-main","on":{"event":"vcs.ref_changed","refs":["refs/heads/main"]},"invoke":[{"target":"checks/core","verb":"test","configuration":{"os":"linux","arch":"x86_64","tokens":[]}}]}}
```

## `struo_run_trigger`

Run everything an activated trigger selects for an event, on this computer.

Requires `struo mcp --allow-run`. Runs the trigger's targets or affected tests with the configurations it declares, within the server's memory budget. Struo does not verify where the event came from, and the event grants no permissions. Isolation, credentials, and reporting a status to the code host stay with the CI job that runs the server. If any part fails, the call returns `isError` together with the full result. Matches `struo run --trigger <id> --event <event-path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "event": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "event": {
          "type": "string",
          "enum": [
            "vcs.ref_changed",
            "vcs.change_proposed",
            "schedule",
            "manual"
          ]
        },
        "ref": {
          "type": "string",
          "minLength": 1,
          "description": "Exact fully qualified ref the event is about: the pushed ref, or a change request's target branch."
        },
        "revision": {
          "type": "string",
          "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$"
        },
        "base": {
          "type": "string",
          "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$",
          "description": "Full commit the change starts from, used by affected invocations."
        }
      },
      "required": [
        "event",
        "ref",
        "revision"
      ]
    }
  },
  "required": [
    "id",
    "event"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"schema":"struo.trigger_run.v1","mode":"simulation","status":"failed","error":"configured trigger target is missing"}
```

## `struo_query_targets`

List every declared target in the workspace, optionally filtered by target kind.

Returns one entry per target with its id, package, name, kind, visibility rules, dependencies, and verbs, as `struo query targets --format json` does. For a target's sources and attributes, call `struo_get_target`. Pass `target` to get that target and everything it depends on. It also accepts the path of a script with `# struo` lines, whose record has `inputs` and `outputs`. Pass `kind` to get only one target kind. A target that needs a tool this computer does not have, such as a platform SDK, stays in the list with its `diagnostics`; any other loading error fails the call. A target that cannot be built for the current configuration has `incompatible`, which lists the `unmet` tokens of `target_compatible_with`. When the cause is a dependency, `through` gives the chain that leads to it.

**Input schema**

```json
{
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
  },
  "additionalProperties": false
}
```

**Example return**

```json
[
  { "id": "packages/core/Core", "package": "packages/core", "name": "Core",
    "kind": "library", "visibility": ["subtree:apps"], "deps": [],
    "dependency_edges": {}, "verbs": ["build"] },
  { "id": "apps/service/Service", "package": "apps/service", "name": "Service",
    "kind": "application", "visibility": [], "deps": ["packages/core/Core"],
    "dependency_edges": { "plugins": ["tools/compiler/Plugin"] },
    "verbs": ["build", "run"] }
]
```

## `struo_query_verbs`

List a target's verbs (`build`, `lint`, `run`, `test`) and what each produces and needs.

Returns the target's id and kind, and one entry per verb. `output_groups` names what running the verb produces, and `requires_outputs` names what must be built first. Matches `struo query verbs <target> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Canonical target id, such as `apps/service/Service`."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "id": "apps/service/Service",
  "kind": "application",
  "verbs": [
    { "name": "build", "output_groups": ["default", "package"],
      "requires_outputs": [] },
    { "name": "run", "output_groups": ["default"],
      "requires_outputs": ["package"] }
  ]
}
```

## `struo_query_schema`

Return the schema of a target kind: its attributes, dependencies, providers, verbs, and starter examples.

Read this before you write a target of this kind. Each attribute has its type and says whether it is required, whether `select()` can set it (`configurable`), and which values it allows. Do not use attributes marked `implemented: false`: validation rejects them. The schema also lists the providers that dependencies must have, the providers the target gives, the tools it needs, and `source_references`, the rules of other build systems it corresponds to. Call `struo_query_example` to read the files of an example. Matches `struo query schema <kind> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "kind": {
      "type": "string",
      "description": "Target kind to introspect. Discover names with `struo_list_target_kinds`."
    }
  },
  "required": [
    "kind"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "kind": "library",
  "docs": "Reusable library target...",
  "attrs": [
    { "name": "mode", "ty": "string", "required": false,
      "configurable": true, "implemented": true }
  ],
  "verbs": [ { "name": "build", "output_groups": ["default"], "requires_outputs": [] } ],
  "providers": ["linkable", "module"],
  "source_references": [
    { "system": "Example Build", "symbol": "example_library",
      "url": "https://example.com/example_library", "use_when": "...",
      "content_digest": "..." }
  ],
  "examples": [
    {
      "slug": "library-minimal",
      "name": "Minimal library",
      "use_when": "..."
    }
  ]
}
```

## `struo_query_example`

Return every file of one starter example of a target kind.

`struo_list_target_kinds` and `struo_query_schema` list the slugs. Adapt the starter to the project instead of copying it: its source files, target names, and paths are samples. Text files have `contents`; binary files have `contents_base64`. To write a whole starter to disk, or one with binary files, use a script that reads the JSON output of the matching command, `struo query example <kind> <slug> --format json`.

**Input schema**

```json
{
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
  "required": [
    "kind",
    "slug"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "slug": "library-minimal",
  "name": "Minimal library",
  "use_when": "...",
  "files": [
    { "path": "struo.star", "contents": "library(\n    name = \"Core\",\n..." }
  ]
}
```

## `struo_list_target_kinds`

Find target kinds by ecosystem or task, with a description and starter examples for each.

Start here to choose a target kind. When the request names ecosystems or test runners, put all of their names in one short `query`, copied from the request. Struo returns the kinds of every one it recognizes and ignores general words, so one call covers a repository with several languages. Omit `query` when you do not know what to look for. `source_references` names the rules of other build systems that a kind can partly replace. Then call `struo_query_schema` for each kind you choose. Matches `struo query target-kinds --query <text> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "query": {
      "type": "string",
      "description": "Short ecosystem, target-kind family, or intent text copied from the user's request."
    }
  },
  "additionalProperties": false
}
```

**Example return**

```json
[
  {
    "kind": "library",
    "docs": "Reusable library target...",
    "source_references": [
      { "system": "Example Build", "symbol": "example_library",
        "url": "https://example.com/example_library", "use_when": "...",
        "content_digest": "..." }
    ],
    "examples": [
      { "slug": "library-minimal", "name": "Minimal library", "use_when": "..." }
    ]
  }
]
```

## `struo_query_module_contract`

Return everything needed to write a project module, which defines a target kind of your own.

Use this when no existing target kind covers an external rule or plugin. Returns the Starlark helpers that declare a kind, the rules its schema must follow, the fields of the implementation's `ctx`, the functions that inspect the computer and declare actions, the line that registers the module, and the steps to maintain it. Includes working starters for a general, a lint, and a test kind, with example results. Check the module with `struo_validate_module`. Matches `struo query module-contract --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {},
  "additionalProperties": false
}
```

**Example return**

```json
{
  "language": "Starlark",
  "registration": "modules(paths = [\"modules/*.star\"])\n",
  "schema_invariants": ["attr.default is optional schema documentation and must be a string..."],
  "context_fields": [
    { "signature": "ctx[\"attr\"]", "purpose": "Typed target attributes." }
  ],
  "action_primitives": [
    { "signature": "write_path(path, content)", "purpose": "Declare a portable file-writing action." },
    { "signature": "materialize_host_file(source, destination)", "purpose": "Snapshot a content-verified absolute host toolchain file into a workspace output." },
    { "signature": "materialize_host_tree(source, destination)", "purpose": "Snapshot a content-verified absolute host directory into a workspace output." }
  ],
  "starter": "def _generated_text_impl(ctx): ...",
  "lint_starter": "def _scripted_lint_impl(ctx): ...",
  "lint_target_starter": "load(\"modules/lint.star\", \"scripted_lint\")\n...",
  "lint_adapter_starter": "import argparse\nimport json\n...",
  "normalized_lint_result_example": {
    "schema": "struo.lint_results.v1",
    "status": "completed"
  },
  "test_starter": "def _scripted_test_impl(ctx): ..."
}
```

## `struo_fetch_external_source`

Fetch source code, metadata, or documentation in UTF-8 from a public HTTPS address.

Use it to read the original rule, plugin, registry record, or build system reference before you write a Struo target kind for it. Accepts only public HTTPS addresses, does not follow redirects, and returns at most 1 MiB. The result has the content, its media type, digest, and size, and `truncated`, which is true when the content was cut. Matches `struo query external-source <url> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "url": {
      "type": "string",
      "description": "Public HTTPS address for external source code, metadata, or documentation."
    },
    "max_bytes": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1048576,
      "default": 262144,
      "description": "Maximum response bytes to return."
    }
  },
  "required": [
    "url"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "url": "https://example.com/rules/example.rule",
  "content_type": "text/plain",
  "content_digest": "...",
  "byte_count": 4120,
  "truncated": false,
  "content": "rule implementation..."
}
```

## `struo_validate_module`

Check a project's Starlark module and return the target kinds it defines, before struo.star registers it.

Call it after you write or change a module and before you declare targets that use it. Evaluates the one file at `path` and returns the schemas of its target kinds, or diagnostics that say how to repair it. Matches `struo query validate-module <path> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Workspace-relative path to a Starlark module file."
    }
  },
  "required": [
    "path"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "valid": true,
  "path": "modules/generated_text.star",
  "target_kinds": [
    { "kind": "generated_text", "providers": ["generated_file"], "verbs": [ { "name": "build", "output_groups": ["default"] } ] }
  ],
  "diagnostics": []
}
```

## `struo_get_target`

Return one target with its sources, dependencies, attributes, verbs, and providers.

Pass the `id` from a `struo_query_targets` summary. The result has the id in `label.id`, dependencies in `deps`, dependencies with a named role in `dependency_edges`, and attributes in `attrs`. Read these before you edit the target. Matches `struo query target <target> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Canonical target id, such as `packages/core/Core`."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "label": { "package": "packages/core", "name": "Core", "id": "packages/core/Core" },
  "kind": "library",
  "srcs": ["src/**/*.src"],
  "visibility": ["subtree:apps"],
  "deps": [],
  "dependency_edges": { "plugins": ["tools/compiler/Plugin"] },
  "attrs": {},
  "verbs": [ { "name": "build", "output_groups": ["default"], "requires_outputs": [] } ],
  "providers": ["linkable", "module"]
}
```

## `struo_query_tests`

List the targets that have a `test` verb.

Call this first to find tests, before you run or filter them. Returns each target's kind, dependencies, labels, and the path of its results, and its test runner when the kind reports one. Matches `struo query tests --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {},
  "additionalProperties": false
}
```

**Example return**

```json
[
  {
    "id": "tests/unit",
    "kind": "test_suite",
    "deps": [],
    "runner": "unit",
    "labels": ["fast"],
    "results_path": ".struo/out/tests/unit/test/test_results.json"
  }
]
```

## `struo_query_affected_tests`

List the test targets that changed files can affect, with the reason for each.

A test is affected when a changed file is an input of the test or of something it depends on, even if the file no longer exists. A file that is no target's input, such as a package manifest, counts as part of the nearest package, and selects the tests that depend on that package. A change to the root `struo.star`, to a module the graph uses, or to a file outside every package selects every test. To run the tests, pass the same paths to `struo_run_tests`. Matches `struo query affected-tests --changed-path <path> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "changed_paths": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "description": "Workspace-relative changed paths. An empty list returns every test target."
    }
  },
  "additionalProperties": false
}
```

**Example return**

```json
[
  {
    "id": "tests/unit",
    "kind": "test_suite",
    "reasons": ["changed test input `tests/unit/spec.src`"]
  }
]
```

## `struo_query_test_plan`

Return a test plan: which tests to run, why, and in which batches.

Saved to a file, the plan can run on another computer with `struo test --plan <file> --batch <id>`, without copying anything else from this one. Select tests with `target` or `changed_paths`, never both. A plan always covers whole targets; choose the batches when you run it. The result gives the reason for each selected test, the test cases Struo knows, and the inputs and configuration the plan is for. When Struo does not know a target's test cases, or they are out of date, the target is one batch. Run it completely with `struo_run_tests` and query again to get batches by file or case. Batch ids do not depend on how many workers run or where. Matches `struo query test-plan --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "changed_paths": {
      "type": "array",
      "items": {
        "type": "string"
      },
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
}
```

**Example return**

```json
{
  "schema": "struo.portable_test_plan.v1",
  "id": "<bound plan digest>",
  "plan": {
    "schema": "struo.test_plan.v1",
    "id": "<scope digest>",
    "selection": {
      "schema": "struo.test_selection.v1",
      "policy": { "mode": "affected", "safety": "conservative", "evidence": "declared_graph_and_package_ownership" },
      "changed_paths": ["src/lib.src"],
      "unmatched_paths": [],
      "tests": [{ "id": "tests/unit", "kind": "test_suite", "reasons": ["changed dependency `lib` input `src/lib.src`"] }]
    },
    "batches": [{ "id": "<batch digest>", "target": "tests/unit", "test_filters": [] }]
  },
  "bindings": [{ "target": "tests/unit", "fingerprint": "<input digest>", "manifest": null }]
}
```

## `struo_run_tests`

Run test targets by id, or the tests that changed files can affect.

Requires `struo mcp --allow-run`. Pass `target` or `targets` to run exactly those. Otherwise, `changed_paths` selects the tests as `struo_query_affected_tests` does.

With exactly one target you can run less. `test_unit` runs one id from `struo_query_test_manifest`, if the target kind supports filtering. `test_batch` runs one batch id from the target's current plan, and cannot be combined with `test_unit` or `changed_paths`. An unknown or outdated batch id fails before anything runs, and the error suggests current ones.

Batches run on local workers, the longest first, judged by earlier runs that did not use the cache. `jobs` limits the workers and does not change the plan or batch ids. `summary_only` returns totals without the test cases.

Failed tests come back as a normal result with `success: false`, not as a tool error. `plan` describes what just ran. `next_plan` is made after the run, from the test cases it found, so use it to see how the next run is divided into batches by file or case. The result also has each batch's attempts and test results.

Matches `struo test <target> --format json` with `--test-unit <unit>` or `--test-batch <id>`, and `struo test --changed-path <path> --jobs <count> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Single canonical target id to run, such as `tests/unit`."
    },
    "targets": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "description": "Canonical target ids to run. Used with `target`, this is deduplicated before execution."
    },
    "changed_paths": {
      "type": "array",
      "items": {
        "type": "string"
      },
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
  },
  "additionalProperties": false
}
```

**Example return**

```json
{
  "plan": { "schema": "struo.test_plan.v1", "id": "<executed plan digest>", "selection": {}, "batches": [] },
  "next_plan": { "schema": "struo.test_plan.v1", "id": "<next plan digest>", "selection": {}, "batches": [] },
  "schedule": {
    "schema": "struo.test_schedule.v1",
    "id": "<attempt-specific digest>",
    "plan_id": "<executed plan digest>",
    "strategy": "longest_estimated_duration_first_dynamic",
    "workers": 2,
    "attempts": [{ "batch_id": "<stable batch digest>", "placement": "local", "worker": "local-1", "status": "passed" }]
  },
  "runs": [
    {
      "batch_id": "<stable batch digest>",
      "target": "tests/unit",
      "exit_code": 0,
      "success": true,
      "record": { "target": "tests/unit", "verb": "test" },
      "results": { "schema": "struo.test_results.v1", "status": "passed" },
      "stderr": ""
    }
  ]
}
```

## `struo_query_test_results`

Return the results of a target's last test run, or of one test case in it.

Reads the saved results in the `struo.test_results.v1` format. Runs nothing and does not load the graph, so it works even when `struo.star` is missing or broken. Set `summary_only` for totals without the test cases.

To inspect one failure, set `case` to the exact id of a test case, which returns a `struo.test_case_result.v1` record. `attempt` picks one of its attempts, counted from 1 in the order the test runner listed them, which may differ from the order in time. It defaults to the last. An attempt number is not a retry by Struo and can mean something else in another run. `case` cannot be combined with `summary_only`, and `attempt` requires `case`.

A case record keeps the status of the target, the case, and the attempt apart, with every field the test runner wrote. `results_digest` is the BLAKE3 digest of the results file. `target_artifacts` lists paths only: Struo does not check that the files exist (`artifact_availability` is `not_checked`) or read them. The suggested rerun command runs the whole target with the current configuration, so it may not reproduce the same result.

With `case`, the results file can be at most 16777216 bytes and the record at most 1048576 bytes of compact JSON; the response itself can be larger. Errors have a `code`, `target`, `attribute`, and `repairs`. Matches `struo query test-results <target> --case <id> --attempt <position> --format json`.

**Input schema**

```json
{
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
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.test_results.v1",
  "target": "tests/unit",
  "runner": { "type": "native", "metadata": {} },
  "status": "passed",
  "summary": { "total": 1, "passed": 1, "failed": 0, "skipped": 0, "flaky": 0 },
  "cases": [{ "id": "tests/unit::case_name", "name": "case_name", "suite": "tests/unit", "status": "passed", "attempts": [{ "status": "passed" }], "runner_metadata": {} }],
  "artifacts": { "logs": [], "native_results": [] }
}
```

## `struo_query_test_manifest`

List the test cases found in a target's last results, with ids for running one.

Pass a unit's `id` to `struo_run_tests` as `test_unit`, but only when `case_filtering` is `runner_args`. When the target has no results yet, the manifest says `whole_target_fallback` and has no units; run the whole target once to fill it. Matches `struo query test-manifest <target> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Canonical target identifier, such as `tests/unit`."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.test_manifest.v1",
  "id": "<stable digest>",
  "target": "tests/unit",
  "runner": "native",
  "source": "normalized_results",
  "listing_supported": true,
  "case_filtering": "runner_args",
  "units": [{ "id": "tests/unit::case_name", "name": "case_name", "suite": "tests/unit" }]
}
```

## `struo_query_test_attempts`

List earlier runs of test batches, with how long each took.

Returns what `struo_run_tests` and `struo test --changed-path` recorded. Each record has the plan, batch, worker, status, cache state, start and end times, duration, and the estimate that decided its place in the queue. `target` keeps one test target, and `limit` the newest records. Matches `struo query test-attempts --target <target> --limit <count> --format json`.

**Input schema**

```json
{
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
  },
  "additionalProperties": false
}
```

**Example return**

```json
[
  {
    "schema": "struo.test_batch_attempt.v1",
    "plan_id": "<stable plan digest>",
    "batch_id": "<stable batch digest>",
    "target": "tests/unit",
    "placement": "local",
    "worker": "local-1",
    "duration_ms": 842,
    "status": "passed",
    "cache": "miss"
  }
]
```

## `struo_query_verification`

Return the saved report of a reproducibility check, without running it again.

Start a check with `verify_reproducible` on `struo_build_target` or `struo_exec_script`. The report says separately whether both runs succeeded, whether their artifacts match, and whether their logs match. It has the result of each run, the paths of the artifacts, a limited list of the files that differ, and what the check does not cover. Two matching runs do not prove that the work is reproducible. Reports and artifacts stay in this workspace and are never published automatically. Matches `struo query verification <id> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string",
      "description": "Verification UUID returned by a completed check."
    }
  },
  "required": [
    "id"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.verification.v1",
  "id": "019a0000-0000-7000-8000-000000000001",
  "success": true,
  "execution_succeeded": true,
  "artifacts_match": true,
  "logs_match": false
}
```

## `struo_query_evidence`

List evidence: records of what Struo ran, and of review findings.

By default, returns the five newest action results. `struo exec`, `struo run`, `struo build`, `struo lint`, and `struo test` write one for each action. Pass `subject` to keep one command, target, or target and verb, such as `cli` or `cli:test`, and `limit` for 1 to 100 records.

For actions of the graph, `input_fingerprint` lists a digest for each source, dependency, toolchain, command, environment, and module input. Compare two records to see which input changed; the values of commands and environment variables are not included. Evidence is history. It does not prove that the inputs are still the same, so run the verb when you need a current result.

Set `type` to `findings` to read recorded review findings instead. Findings are claims: `recorded_by` says who supplied them, and `concluded_by` says who reached them according to the recorder. Never record findings to satisfy a check. Set `at` to a revision to group findings by subject and reviewer. Each group says whether its newest review that applies is `fresh`, `stale` (with the changed paths, when the reviewed commit is present), or `unknown` (with a reason). `stale` keeps only the stale and unknown groups, at `HEAD` unless you set `at`, and `all` lists every record with its freshness. `groups_total` counts every group, so a short list does not mean that the rest is fresh.

Matches `struo query evidence --format json` with `--limit`, `--type`, `--status`, `--concluded-by`, `--at`, `--stale`, and `--all`.

**Input schema**

```json
{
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
      "enum": [
        "action_result",
        "findings"
      ],
      "description": "Record type. Defaults to `action_result`, or to `findings` when `at`, `stale`, or `all` is set."
    },
    "status": {
      "type": "string",
      "enum": [
        "passed",
        "failed",
        "open",
        "clear"
      ],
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
  },
  "additionalProperties": false
}
```

**Example return**

```json
[
  {
    "schema": "struo.evidence.v1",
    "id": "8d65122cd9dcddc8d5d9a8458ff42a40fe3dd7acbd4e0563fd7f9e8fb19b0c44",
    "kind": "action_result",
    "subject": { "kind": "target", "id": "cli", "verb": "test" },
    "status": "passed",
    "action_digest": "0476bde2e7d8d1a64d9bd6f589ef5b443d0f60b71e2ad6f1c5bd7a2c4c41223f",
    "input_digest": "8ed3f6ad685b959ead7022518e1af76cd816f8e8ec7ccd5f5814ccfb820e6a41",
    "input_fingerprint": {
      "schema": "struo.input_fingerprint.v1",
      "input_digest": "8ed3f6ad685b959ead7022518e1af76cd816f8e8ec7ccd5f5814ccfb820e6a41",
      "components": [
        {
          "category": "source",
          "label": "src/lib.rs",
          "digest": "1111111111111111111111111111111111111111111111111111111111111111"
        },
        {
          "category": "dependency",
          "label": "core",
          "digest": "2222222222222222222222222222222222222222222222222222222222222222"
        }
      ]
    },
    "cache": "miss",
    "exit_code": 0,
    "stdout": "b439bb065d84034c2e7172c1709eb28797c9bd7f2c64c5d1a1d9c1118f6f9d7e",
    "created_at_unix_ms": 1812345678901
  }
]
```

## `struo_query_loop_runs`

List loop runs in this workspace, newest first.

Returns the runs of `loop` targets that `struo run <loop>` started here. Each run reports its loop, key, status (`running`, `waiting`, `needs_attention`, `nothing_to_change`, `passed`, `failed`, or `fenced`, when a changed definition replaced it), the reason, the latest commit, how many send-backs it used, and each step's status. Pass `target` to keep one loop's runs. Reading runs never advances them. Matches `struo query loop-runs --loop <loop> --limit <count> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Optional loop target id, such as `workflows/fix-issue`."
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100,
      "default": 20,
      "description": "Newest runs to return."
    }
  },
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.loop_runs.v1",
  "runs": [{
    "schema": "struo.loop_report.v1",
    "run": "019b3c5e-...",
    "loop": "workflows/fix-issue",
    "key": "412",
    "status": "waiting",
    "reason": "`approved` is pending",
    "retries": 1,
    "steps": [{ "step": "write", "status": "changed" }]
  }]
}
```

## `struo_query_loop_audit`

Show the secrets and outbound requests that a loop run's steps used.

Returns a record for each secret a step read and each outbound request its proxy allowed or refused, with the step, attempt, and action it belongs to. Records never contain secret values or URL query strings. A run keeps a limited number of them, and `dropped` counts the ones that did not fit. Pass `step` to keep one step's records. Matches `struo query loop-audit <run> --step <step> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "run": {
      "type": "string",
      "description": "Run id from struo_query_loop_runs."
    },
    "step": {
      "type": "string",
      "description": "Optional step name."
    }
  },
  "required": [
    "run"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.loop_audit.v1",
  "run": "019b3c5e-...",
  "loop": "workflows/fix-issue",
  "dropped": 0,
  "records": [{ "kind": "secret", "record": { "secret": "forge-write", "source_kind": "env", "attribution": { "step": "open_pull_request", "attempt": 1 } } }]
}
```

## `struo_query_graph_fingerprint`

Return one digest of the whole graph, to compare checkouts or computers.

The digest covers every target declaration, the contents of every declared source file, the root `struo.star`, and `mise.toml` and `mise.lock` if they exist. Identical checkouts on different computers have the same digest. When two digests differ, compare `components`, which gives the category, label, and digest of each target, source, toolchain file, and manifest. Set `include_sources`, `include_toolchain`, or `include_manifest` to false to leave a category out, for example to compare only the structure of the graph. Matches `struo query graph-fingerprint [--no-sources --no-toolchain --no-manifest] --format json`.

**Input schema**

```json
{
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
  },
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.graph_fingerprint.v1",
  "digest": "a046fc32a4c232b7320b4249d630ec5a4fef9ae8c3313a65754f33cc31375676",
  "target_count": 2,
  "source_count": 1,
  "components": [
    { "category": "target", "label": "pkg/lib", "digest": "1111111111111111111111111111111111111111111111111111111111111111" },
    { "category": "source", "label": "pkg/lib.rs", "digest": "2222222222222222222222222222222222222222222221111111111111111111" },
    { "category": "toolchain", "label": "mise.toml", "digest": "3333333333333333333333333333333333333333333333333333333333333333" }
  ]
}
```

## `struo_export_graph_repro`

Export a copy of the workspace's native projects, without their code, and draft an issue about a graph problem.

Requires `struo mcp --allow-run`. Use it when a native project's graph fails to load or differs from what the native build system builds, instead of changing the project to work around Struo. Writes `.struo/graph-repro`, replacing only the files of an earlier export there, and sends nothing.

`workspace/` has the same files as every native project. Native manifests and committed toolchain facts keep their contents. Sources that Struo reads to work out the graph keep only the lines it reads, such as imports. Every other file is empty. `repro.json` records the Struo version, the platform, the loaded graph, diagnostics, and the loading error if there is one. In it, the paths of the workspace and home directory become `$WORKSPACE` and `$HOME`. Credentials in copied URLs and values of environment attributes become `<redacted>`.

`ISSUE.md` is a drafted issue based only on those facts, and `graph-repro.tar.gz` is the archive to attach to it. `issue` in the result gives the repository, title, body file, and a prefilled link. Ask the user to review the copied and reduced files and `repro.json` before opening the issue, and to attach the archive in the browser. Matches `struo query graph-repro --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {},
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.graph_repro_export.v1",
  "directory": "/work/project/.struo/graph-repro",
  "archive": "/work/project/.struo/graph-repro/graph-repro.tar.gz",
  "copied": ["project.lock", "project.native"],
  "redacted_count": 42,
  "target_count": null,
  "load_error": "loading graph: target kind resolver failed for `native`",
  "issue": {
    "repository": "tuist/struo",
    "title": "Native graph fails to load: native",
    "body_path": "/work/project/.struo/graph-repro/ISSUE.md",
    "url": "https://github.com/tuist/struo/issues/new?title=..."
  }
}
```

## `struo_query_toolchain_facts`

Report whether the committed facts of each toolchain are valid, without running a toolchain.

Facts are what Struo knows about the installation that a `toolchain(...)` entry in the root `struo.star`, called an instance, stands for. Each instance is `valid`, `missing`, `stale`, or `unsupported`. One that is not valid has a `code`, a `message`, and `repairs`, such as the refresh command to run on a computer with the toolchain. `ok` is false when any instance is not valid. Does not check the schema of a facts record, which only the target kind that reads it knows. To measure the installation itself, call `struo_check_toolchain_facts`. Matches `struo query toolchain-facts [instance]`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "instance": {
      "type": "string"
    }
  },
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.toolchain_facts.v1",
  "ok": false,
  "instances": [
    {"instance": {"name": "compiler-12", "family": "example-compiler"}, "state": "stale", "code": "toolchain_facts_stale", "repairs": ["run `struo edit refresh-toolchain-facts compiler-12` on a machine with the toolchain"]}
  ]
}
```

## `struo_check_toolchain_facts`

Measure installed toolchains again and compare them with their committed facts, writing nothing.

Measures each installation in two places with different system images, without using any cache. `executors` names up to two infrastructures to measure on, whose executors Struo must supervise; if you name fewer than two, this computer is the other place. `sources` reports each place, its image identity, and the digest of its record. An instance fails with `toolchain_facts_unverifiable` when no two suitable places have different images, `toolchain_facts_disagree` when their records differ, and `toolchain_facts_stale` when they agree on a record that differs from the committed one. Matches `struo query check-toolchain-facts [instance] [--executor NAME]...`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "instance": {
      "type": "string"
    },
    "executors": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "maxItems": 2
    }
  },
  "additionalProperties": false
}
```

**Example return**

```json
{"ok": false, "instances": [{"instance": "compiler-12", "outcome": "failed", "code": "toolchain_facts_stale", "sources": [{"place": "a worker of infrastructure `pool`", "identity": "image sha256:...", "digest": "sha256:..."}, {"place": "this host", "identity": "host ...", "digest": "sha256:..."}]}]}
```

## `struo_refresh_toolchain_facts`

Measure installed toolchains again and update their facts files.

Requires `struo mcp --allow-run`. Updates all of an instance's files together or none of them, and reports `committed`, `unchanged`, or `failed` for each instance. `committed` means the files were written; it does not make a Git commit. Calling it again after a lost response is safe. If the facts file or the instance in `struo.star` changes during the call, the instance fails with `toolchain_facts_conflict` and its files stay as they were.

`executors` names an infrastructure on whose worker to measure, so a computer without the toolchain can refresh its facts. Without it, Struo measures on this computer. An executor whose commands Struo does not supervise fails with `toolchain_guard_unavailable`.

`verify` measures in two places with different system images, without caches, and writes only when both records agree. The places are the named executor and this computer, or two named executors. `sources` reports both. Without agreement, it writes nothing and fails with `toolchain_facts_unverifiable` or `toolchain_facts_disagree`. `force`, `add_set`, and `prune_sets` are accepted but have no effect in this version. Matches `struo edit refresh-toolchain-facts [instance...]`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "instances": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "executors": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "maxItems": 2
    },
    "verify": {
      "type": "boolean"
    },
    "force": {
      "type": "boolean"
    },
    "add_set": {
      "type": "boolean"
    },
    "prune_sets": {
      "type": "boolean"
    }
  },
  "additionalProperties": false
}
```

**Example return**

```json
{"ok": true, "instances": [{"instance": "compiler-12", "outcome": "unchanged", "digest": "sha256:..."}]}
```

## `struo_lock`

Pin the versions of dependencies and tools in struo.lock/.

Requires `struo mcp --allow-run`. Call it when a build fails with `lock.stale`. Without arguments, it keeps every pin the manifests still accept, adds missing ones, and removes unused ones. `update` moves the packages or tools in `packages`, or all of them when you name none, to the newest versions the manifests accept. `check` writes nothing and reports `ok: false` when a file is out of date. Matches `struo lock [--check] [--update [NAME[@VERSION]...]]`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "update": {
      "type": "boolean"
    },
    "check": {
      "type": "boolean"
    },
    "packages": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "additionalProperties": false
}
```

**Example return**

```json
{
  "schema": "struo.lock.v1",
  "ok": true,
  "projects": [
    {"path": "struo.lock/crates", "changed": true, "packages": 12, "changes": [{"name": "crates/serde", "from": ["1.0.219"], "to": ["1.0.228"]}], "notes": []}
  ]
}
```

## `struo_edit_toolchain`

Add, change, or remove a `toolchain(...)` entry, called an instance, in the root struo.star.

Requires `struo mcp --allow-run`. Fields you leave out keep their value. `select`, `platforms`, and `components` replace the whole value. `clear_components` removes `components`, so the family's defaults apply, and `remove` deletes the instance. Struo checks the result with the rules it uses to load `struo.star`. If the check fails, it does not write the file, and `diagnostics` says how to repair the call. Matches `struo edit toolchain <instance>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "instance": {
      "type": "string"
    },
    "family": {
      "type": "string"
    },
    "select": {
      "type": "object"
    },
    "platforms": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "components": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "clear_components": {
      "type": "boolean"
    },
    "facts": {
      "type": "string"
    },
    "default": {
      "type": "boolean"
    },
    "remove": {
      "type": "boolean"
    }
  },
  "required": [
    "instance"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"ok": true, "applied": true, "changed": true, "path": "/work/project/struo.star"}
```

## `struo_validate_script`

Check the `# struo` lines of a script, and return what they declare.

Call it before `struo_exec_script`. Put the lines directly after the shebang, one value each, in quotes: `# struo input "input.txt"` and `# struo output "output.txt"`. Plural names, colons, and unquoted paths are invalid. Returns the script's runtime, inputs, outputs, the scripts it needs, fingerprints, names of environment variables, working directory, and its policies for remote execution and symbolic links in outputs. A script with mistakes returns `{ valid: false, diagnostics: [...] }`. Matches `struo query script <path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Workspace-relative annotated script path."
    }
  },
  "required": [
    "path"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "valid": true,
  "path": "scripts/build.sh",
  "contract": {
    "path": "scripts/build.sh",
    "runtime": "sh",
    "runtime_args": [],
    "inputs": ["src/**"],
    "outputs": ["dist/**"],
    "needs": [],
    "fingerprints": [],
    "env_vars": []
  }
}
```

## `struo_exec_script`

Run a script with `# struo` lines, or reuse its cached result.

Requires `struo mcp --allow-run`. Checks the script's `# struo` lines first, as `struo_validate_script` does. Returns standard output, standard error, the exit code, the action digest, whether the result came from the cache, and the matching evidence, and writes the declared outputs. To check that the cache works, call it twice without changing the inputs. Matches `struo exec --script <path>`.

Set `verify_reproducible` to check whether the script gives the same result twice. It then runs the script and the scripts it needs in two private copies of the workspace, each with an empty Struo cache, and returns a `struo.verification.v1` report that compares artifacts and logs separately. It keeps both results and does not change the outputs in the workspace. The caches of other tools, absolute paths, network services, and other side effects are not isolated, so make sure the user agrees to running the script repeatedly. Matches `struo exec --verify-reproducible --script <path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Workspace-relative annotated script path."
    },
    "args": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "description": "Arguments passed to the script after its path."
    },
    "verify_reproducible": {
      "type": "boolean",
      "default": false,
      "description": "Run and retain two private trials instead of normal cached execution. Returns struo.verification.v1."
    }
  },
  "required": [
    "path"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "path": "scripts/build.sh",
  "success": true,
  "exit_code": 0,
  "stdout": "built\n",
  "stderr": "",
  "record": {
    "action_digest": "0476bde2e7d8d1a64d9bd6f589ef5b443d0f60b71e2ad6f1c5bd7a2c4c41223f",
    "cache": "hit",
    "exit_code": 0
  },
  "evidence_subject": "0476bde2e7d8d1a64d9bd6f589ef5b443d0f60b71e2ad6f1c5bd7a2c4c41223f",
  "evidence": []
}
```

## `struo_build_target`

Build a target and everything it depends on.

Requires `struo mcp --allow-run`. The cache depends on what the targets declare, so even the first build in a new workspace can reuse results made elsewhere. The result has the exit code, messages from Struo and its tools in `stderr`, and up to 64 KiB of each log the target declares in `captured_stdout` and `captured_stderr`, which are null when it declares none. A failed build comes back as a normal result with `success: false`, not as a tool error. Matches `struo build <target> --format json`.

Set `verify_reproducible` to check whether the target builds the same way twice. It then builds the target and its dependencies in two private copies of the workspace, each with an empty Struo cache, and returns a `struo.verification.v1` report that compares artifacts and logs separately. It keeps both results and does not change the outputs in the workspace. The caches of other tools, absolute paths, network services, and other side effects are not isolated. Matches `struo build --verify-reproducible <target>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Target id to build, such as `apps/service/Service` or `./Service`."
    },
    "verify_reproducible": {
      "type": "boolean",
      "default": false,
      "description": "Run and retain two private trials instead of normal cached execution. Returns struo.verification.v1."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "target": "apps/service/Service",
  "verb": "build",
  "exit_code": 0,
  "success": true,
  "record": {
    "target": "apps/service/Service",
    "kind": "application",
    "verb": "build",
    "cache": "miss",
    "outputs": [".struo/out/apps/service/Service/package"]
  },
  "stderr": ""
}
```

## `struo_lint_target`

Lint a target and return the findings.

Requires `struo mcp --allow-run`. Runs the analyzer with the project's own configuration and returns its findings in one format for every analyzer, `struo.lint_results.v1`. Warnings and errors give `success: false`, and the result still lists every finding. Struo caches the analyzer's output in the Static Analysis Results Interchange Format (SARIF). Matches `struo lint <target> --format json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Target id whose lint verb should run."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "target": "quality/python/lint",
  "verb": "lint",
  "exit_code": 1,
  "success": false,
  "record": {
    "schema": "struo.lint_results.v1",
    "target": "quality/python/lint",
    "status": "completed",
    "complete": true,
    "summary": {"total": 1, "errors": 0, "warnings": 1, "notes": 0},
    "findings": [{"analyzer": "ruff", "rule_id": "F401", "severity": "warning", "message": "imported but unused"}]
  },
  "stderr": ""
}
```

## `struo_validate_actions`

Run a target's actions in a private sandbox to find files they use without declaring them.

Requires `struo mcp --allow-run`, because it runs the target's commands. Does not use the action cache. Reports changes to files that the action does not declare, in the sandbox and in the real workspace, and says how to repair the inputs and outputs.

On Linux (x86-64 and arm64) and macOS it also traces reads. Each workspace file that the action tried to read without declaring it becomes an `undeclared_read` diagnostic. Struo then adds the file and runs the action again, so one call reports every undeclared read up to the point where the action succeeds. On Linux, `host_reads` lists the files read outside the workspace. When reads cannot be traced, the action has a `trace_unavailable` diagnostic and is not valid, because undeclared reads may be missing.

Some things are not found. Declared inputs that the action never reads are not reported. Reads by another process, such as a daemon reached over a socket, are not seen; the report lists a socket connection as a limitation. On macOS, a command that applies its own sandbox fails, because Struo traces with Seatbelt and its sandboxes cannot be nested; the report lists this as a limitation too. Linux traces with ptrace. Matches `struo query validate-actions <target> --verb <name>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Canonical target id."
    },
    "verb": {
      "type": "string",
      "default": "build",
      "description": "Verb to validate."
    },
    "action": {
      "type": "integer",
      "minimum": 0,
      "description": "Optional zero-based action index."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{"valid":false,"target":"pkg/tool","verb":"build","actions_run":1,"diagnostics":[{"code":"undeclared_write","target":"pkg/tool","attribute":"outputs","repairs":["Declare this path as an output or stop writing it"]}]}
```

## `struo_run_target`

Run a target, such as an app or a command, and wait for it to finish.

Requires `struo mcp --allow-run`. Builds what the target needs first. Each target kind decides what `arguments` means, so read its schema with `struo_query_schema` before you pass any. Set `visible` to ask for a visible interface, if the kind supports one. Actions that cannot be cached run every time. The result has messages from Struo and its tools in `stderr`, and up to 64 KiB of the target's `stdout.log` and `stderr.log` in `captured_stdout` and `captured_stderr`, which are null when the target does not declare that log. To start a process and follow it while it runs, use `struo_start_target`. Matches `struo run <target> --format json`.

**Input schema**

```json
{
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
      "items": {
        "type": "string"
      },
      "description": "Target-kind-specific arguments supplied to the generic run verb. Inspect the target-kind schema before setting this field."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "target": "apps/service/Service",
  "verb": "run",
  "exit_code": 0,
  "success": true,
  "record": {
    "target": "apps/service/Service",
    "kind": "application",
    "verb": "run",
    "cache": "bypass",
    "outputs": []
  },
  "stderr": ""
}
```

## `struo_start_target`

Start a target in the background and return its session id.

Requires `struo mcp --allow-run`. Returns at once, while the process keeps running. Pass the `session_id` to `struo_runtime_status`, `struo_runtime_logs`, and `struo_stop_runtime`. Standard output and standard error are saved under `.struo/runtime/<session_id>/`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "string",
      "description": "Target id to start, such as `tools/demo/LaunchService` or `./LaunchService`."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "session_id": "tools-demo-LaunchService-123-1812345678901",
  "target": "tools/demo/LaunchService",
  "status": "starting",
  "session_dir": ".struo/runtime/tools-demo-LaunchService-123-1812345678901",
  "stdout": ".struo/runtime/tools-demo-LaunchService-123-1812345678901/stdout.log",
  "stderr": ".struo/runtime/tools-demo-LaunchService-123-1812345678901/stderr.log"
}
```

## `struo_runtime_status`

Return the status of a target that `struo_start_target` started.

Requires `struo mcp --allow-run`.

`status` can be `starting`, `running`, `stopping`, `stopped`, `exited`, or `failed`. Struo reads it from `.struo/runtime/<session_id>/session.json`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "session_id": {
      "type": "string",
      "description": "Session id returned by `struo_start_target`."
    }
  },
  "required": [
    "session_id"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "session_id": "tools-demo-LaunchService-123-1812345678901",
  "target": "tools/demo/LaunchService",
  "status": "running",
  "pid": 4242
}
```

## `struo_runtime_logs`

Read the output of a target that `struo_start_target` started.

Requires `struo mcp --allow-run`.

Returns one record per line of standard output and standard error. Pass `source` to get only one of them, and the `cursor` of an earlier record to get only newer ones.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "session_id": {
      "type": "string",
      "description": "Session id returned by `struo_start_target`."
    },
    "source": {
      "type": "string",
      "enum": [
        "stdout",
        "stderr"
      ],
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
  "required": [
    "session_id"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "session_id": "tools-demo-LaunchService-123-1812345678901",
  "records": [
    { "cursor": "stdout:000000000000", "source": "stdout", "level": "info", "message": "ready" }
  ]
}
```

## `struo_stop_runtime`

Ask a target that `struo_start_target` started to stop.

Requires `struo mcp --allow-run`.

The process may still be running when the call returns. Call `struo_runtime_status` to see whether it has stopped.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "session_id": {
      "type": "string",
      "description": "Session id returned by `struo_start_target`."
    }
  },
  "required": [
    "session_id"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "session_id": "tools-demo-LaunchService-123-1812345678901",
  "target": "tools/demo/LaunchService",
  "status": "stopping"
}
```

## `struo_validate_workspace`

Check the whole graph for mistakes, without running anything.

Call this after you write a starter or change `struo.star`, and before you build, run, or test. Checks the attributes of every target, duplicate ids, source patterns, and dependencies: missing ones, ones the target may not see, ones without the providers it needs, and cycles. Each diagnostic names the target and attribute, and suggests repairs. Matches `struo query validate-workspace`.

**Input schema**

```json
{
  "type": "object",
  "properties": {},
  "additionalProperties": false
}
```

**Example return**

```json
{
  "valid": false,
  "target_count": 1,
  "diagnostics": [
    {
      "code": "missing_dependency",
      "message": "target `apps/service/Service` depends on missing target `packages/core/Core`",
      "target": "apps/service/Service",
      "attribute": "deps",
      "repairs": ["Declare target `packages/core/Core` or remove it from `deps`"]
    }
  ]
}
```

## `struo_validate_target`

Check one proposed target against the schema of its kind, before you write it.

Checks the name, the kind, the named dependency roles, that required attributes are present, and that every attribute exists and has the right type. Does not check that dependencies exist; `struo_validate_workspace` does that once the target is declared. Returns `{ valid: true }`, or `{ valid: false, diagnostics: [...] }`, where each diagnostic has a `code`, the `target` id, the `attribute` when there is one, and `repairs` you can apply. Matches `struo query validate-target --file <path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "target": {
      "type": "object",
      "description": "The target as an object with `name`, `kind`, optional `deps`, `dependencies`, `srcs`, and `attrs`."
    }
  },
  "required": [
    "target"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "valid": false,
  "diagnostics": [
    {
      "code": "missing_required_attr",
      "message": "target kind `library` requires attribute `visibility`",
      "target": "Core",
      "attribute": "visibility"
    }
  ]
}
```

## `struo_apply_edit`

Create, update, or delete targets of one directory in the root struo.star.

Requires `struo mcp --allow-run`. Applies all the operations or none. If `package` has no targets yet, Struo adds a function for it and the `directory(...)` call that names it. Only the arguments that change are rewritten, so `glob()`, `select()`, and other expressions in the rest stay. A target that a macro or loop declares is refused with `declared_indirectly`; edit the file directly instead.

Returns `{ applied: true, changed: <bool>, path: <manifest path> }`. `changed` is false when the targets already are as requested, and then nothing is written. An invalid edit returns `{ applied: false, diagnostics: [...] }`, with the same diagnostics as `struo_validate_target`. Matches `struo edit apply --file <path>`.

**Input schema**

```json
{
  "type": "object",
  "properties": {
    "package": {
      "type": "string",
      "description": "Package directory relative to the workspace root, such as `packages/core`. Use `\"\"` for the root manifest."
    },
    "operations": {
      "type": "array",
      "description": "Ordered list of operations. Each is `{ op: \"create\", target: {...} }`, `{ op: \"update\", target_name: \"...\", set: {...} }`, or `{ op: \"delete\", target_name: \"...\" }`. Target attributes go under `attrs`; other keys are rejected. `set.attrs` replaces every attribute, so include the ones to keep.",
      "items": {
        "type": "object"
      }
    }
  },
  "required": [
    "package",
    "operations"
  ],
  "additionalProperties": false
}
```

**Example return**

```json
{
  "applied": true,
  "changed": true,
  "path": "struo.star"
}
```
