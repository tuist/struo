"""Formats migrated targets as `struo.star` source."""

import json

from .starlark import Concat, Glob, Select

INDENT = "    "


def value(v, depth=1):
    if isinstance(v, Glob):
        exclude = f", exclude = {value(list(v.exclude), depth)}" if v.exclude else ""
        return f"glob({value(list(v.include), depth)}{exclude})"
    if isinstance(v, Concat):
        return " + ".join(value(part, depth) for part in v.parts)
    if isinstance(v, Select):
        return f"select({value(dict(v.branches), depth)})"
    if isinstance(v, bool):
        return "True" if v else "False"
    if isinstance(v, (str, int)):
        return json.dumps(v)
    pad, inner = INDENT * depth, INDENT * (depth + 1)
    if isinstance(v, list):
        if not v:
            return "[]"
        if len(v) == 1 and not isinstance(v[0], (list, dict)):
            return f"[{value(v[0], depth)}]"
        return "[\n" + "".join(f"{inner}{value(item, depth + 1)},\n" for item in v) + pad + "]"
    if isinstance(v, dict):
        if not v:
            return "{}"
        return "{\n" + "".join(
            f"{inner}{json.dumps(k)}: {value(item, depth + 1)},\n" for k, item in v.items()
        ) + pad + "}"
    raise TypeError(f"cannot emit {v!r}")


def call(kind, kwargs):
    ordered = sorted(kwargs.items(), key=lambda item: item[0] == "visibility")
    body = "".join(f"{INDENT}{key} = {value(v)},\n" for key, v in ordered)
    return f"{kind}(\n{body})\n"


def commented(source, reason, status="not migrated"):
    lines = [f"# migrate-to-struo: {status}. {reason}"]
    lines += [f"# {line}".rstrip() for line in source.splitlines()]
    return "\n".join(lines) + "\n"
