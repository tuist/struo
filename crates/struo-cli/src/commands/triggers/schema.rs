use serde_json::{json, Value};

pub(crate) fn declaration() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": { "type": "string", "pattern": "^[A-Za-z0-9][A-Za-z0-9_-]*$" },
            "on": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "event": { "type": "string", "enum": struo_frontend::TRIGGER_EVENTS },
                    "refs": {
                        "type": "array", "minItems": 1, "uniqueItems": true,
                        "items": {
                            "type": "string", "minLength": 1,
                            "description": "Fully qualified ref, such as refs/heads/main, or a pattern: `*` matches within one segment, a `**` segment matches any number, such as refs/heads/release/* or refs/tags/**."
                        }
                    }
                },
                "required": ["event", "refs"]
            },
            "invoke": {
                "type": "array", "minItems": 1,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "target": {
                            "type": "string", "minLength": 1,
                            "description": "Exact canonical workspace-relative target id. Omit when affected is true."
                        },
                        "affected": {
                            "type": "boolean",
                            "description": "Run the tests the change from the observation's base to its revision affects, instead of one target. Requires capability test. Without a base, every test runs."
                        },
                        "capability": { "type": "string", "enum": ["build", "test", "run"] },
                        "configuration": {
                            "type": "object",
                            "additionalProperties": false,
                            "properties": {
                                "os": { "type": "string", "minLength": 1 },
                                "arch": { "type": "string", "minLength": 1 },
                                "tokens": {
                                    "type": "array", "uniqueItems": true,
                                    "items": { "type": "string", "minLength": 1 }
                                },
                                "platform": {
                                    "type": "string", "minLength": 1,
                                    "description": "A platform the root manifest declares, applied as --config platform=<name>. Its os and arch must match."
                                },
                                "flags": {
                                    "type": "object",
                                    "patternProperties": { "^[^=]+$": { "type": "string", "minLength": 1 } },
                                    "additionalProperties": false,
                                    "description": "Values for flags the root manifest declares, applied as --config <flag>=<value>."
                                }
                            },
                            "required": ["os", "arch", "tokens"]
                        }
                    },
                    "required": ["capability", "configuration"]
                }
            }
        },
        "required": ["id", "on", "invoke"]
    })
}

pub(crate) fn observation() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "event": { "type": "string", "enum": struo_frontend::TRIGGER_EVENTS },
            "ref": { "type": "string", "minLength": 1, "description": "Exact fully qualified ref the event is about: the pushed ref, or a change request's target branch." },
            "revision": { "type": "string", "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$" },
            "base": { "type": "string", "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$", "description": "Full commit the change starts from, used by affected invocations." }
        },
        "required": ["event", "ref", "revision"]
    })
}
