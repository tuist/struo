"""Reads Bazel BUILD and MODULE files without running Bazel.

BUILD files are a declarative subset of Starlark, which parses as Python.
Only literal values, list and string concatenation, top-level variables,
`glob` and `select` are evaluated. Everything else is reported instead of
guessed, so a migration never invents values.
"""

import ast
import fnmatch
from dataclasses import dataclass, field


@dataclass(frozen=True)
class Glob:
    include: tuple
    exclude: tuple = ()


@dataclass(frozen=True)
class Concat:
    parts: tuple  # lists, globs and selects, emitted joined by `+`


def has_select(value):
    return isinstance(value, Select) or (
        isinstance(value, Concat) and any(isinstance(part, Select) for part in value.parts)
    )


@dataclass(frozen=True)
class Select:
    branches: tuple  # ((condition, value), ...) in source order


class Unsupported(Exception):
    def __init__(self, message, node):
        super().__init__(message)
        self.line = getattr(node, "lineno", 0)


@dataclass
class Call:
    function: str
    kwargs: dict
    unevaluated: dict  # kwarg -> reason it could not be evaluated
    line: int
    end_line: int
    source: str


@dataclass
class Statement:
    """A top-level statement the reader does not interpret."""

    line: int
    end_line: int
    source: str
    reason: str


@dataclass
class BuildFile:
    loads: dict = field(default_factory=dict)  # local symbol -> (.bzl label, exported symbol)
    calls: list = field(default_factory=list)
    skipped: list = field(default_factory=list)


def read_build_file(source):
    tree = ast.parse(source)
    lines = source.splitlines()
    env = {}
    build = BuildFile()

    def segment(node):
        return "\n".join(lines[node.lineno - 1 : node.end_lineno])

    for stmt in tree.body:
        if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Constant):
            continue
        if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call):
            call = stmt.value
            if not isinstance(call.func, ast.Name):
                build.skipped.append(
                    Statement(stmt.lineno, stmt.end_lineno, segment(stmt), "calls a method or attribute")
                )
                continue
            if call.func.id == "load":
                _read_load(call, build)
                continue
            kwargs, unevaluated = {}, {}
            for keyword in call.keywords:
                if keyword.arg is None:
                    unevaluated["**"] = "uses **kwargs expansion"
                    continue
                try:
                    kwargs[keyword.arg] = evaluate(keyword.value, env)
                except Unsupported as error:
                    unevaluated[keyword.arg] = str(error)
            if call.args:
                unevaluated["*"] = "passes positional arguments"
            build.calls.append(
                Call(call.func.id, kwargs, unevaluated, stmt.lineno, stmt.end_lineno, segment(stmt))
            )
            continue
        if (
            isinstance(stmt, ast.Assign)
            and len(stmt.targets) == 1
            and isinstance(stmt.targets[0], ast.Name)
        ):
            try:
                env[stmt.targets[0].id] = evaluate(stmt.value, env)
                continue
            except Unsupported as error:
                reason = f"assigns a value the migration cannot evaluate: {error}"
        else:
            reason = f"`{type(stmt).__name__}` statements are not evaluated"
        build.skipped.append(Statement(stmt.lineno, stmt.end_lineno, segment(stmt), reason))
    return build


def _read_load(call, build):
    if not call.args or not isinstance(call.args[0], ast.Constant):
        return
    label = call.args[0].value
    for arg in call.args[1:]:
        if isinstance(arg, ast.Constant):
            build.loads[arg.value] = (label, arg.value)
    for keyword in call.keywords:
        if isinstance(keyword.value, ast.Constant):
            build.loads[keyword.arg] = (label, keyword.value.value)


def evaluate(node, env):
    if isinstance(node, ast.Constant):
        if isinstance(node.value, (str, int, bool)) or node.value is None:
            return node.value
        raise Unsupported(f"unsupported literal {node.value!r}", node)
    if isinstance(node, (ast.List, ast.Tuple)):
        return [evaluate(item, env) for item in node.elts]
    if isinstance(node, ast.Dict):
        if any(key is None for key in node.keys):
            raise Unsupported("dict unpacking", node)
        return {evaluate(k, env): evaluate(v, env) for k, v in zip(node.keys, node.values)}
    if isinstance(node, ast.Name):
        if node.id in ("True", "False", "None"):
            return {"True": True, "False": False, "None": None}[node.id]
        if node.id in env:
            return env[node.id]
        raise Unsupported(f"`{node.id}` is not a top-level constant in this file", node)
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        return _concat(evaluate(node.left, env), evaluate(node.right, env), node)
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
        if node.func.id == "glob":
            return _glob(node, env)
        if node.func.id == "select":
            if len(node.args) != 1 or node.keywords:
                raise Unsupported("select() with options other than one dict", node)
            branches = evaluate(node.args[0], env)
            if not isinstance(branches, dict):
                raise Unsupported("select() argument is not a dict", node)
            return Select(tuple(branches.items()))
        raise Unsupported(f"calls `{node.func.id}()`", node)
    raise Unsupported(f"`{ast.unparse(node)}` is not a literal", node)


def _glob(node, env):
    args = [evaluate(arg, env) for arg in node.args]
    kwargs = {k.arg: evaluate(k.value, env) for k in node.keywords}
    include = kwargs.pop("include", args[0] if args else [])
    exclude = kwargs.pop("exclude", args[1] if len(args) > 1 else [])
    kwargs.pop("allow_empty", None)
    if kwargs:
        raise Unsupported(f"glob() option {sorted(kwargs)[0]}", node)
    return Glob(tuple(include), tuple(exclude))


def _concat(left, right, node):
    if isinstance(left, str) and isinstance(right, str):
        return left + right
    if has_select(left) or has_select(right):
        # Struo adds selects and lists the way Bazel does, so keep the sum.
        parts = []
        for side in (left, right):
            if isinstance(side, Concat):
                parts.extend(side.parts)
            elif isinstance(side, (list, Select)):
                parts.append(side)
            else:
                raise Unsupported("adds select() to a value that is not a list", node)
        return Concat(tuple(parts))
    if isinstance(left, list) and isinstance(right, list):
        return left + right
    if isinstance(left, (list, Glob)) and isinstance(right, (list, Glob)):
        # Plain paths are valid patterns, so the sum is one glob. Bazel
        # applies each glob's excludes to its own patterns only, so refuse
        # sums where a merged exclude would also drop the other side's files.
        parts = [left, right]
        for this, other in (parts, parts[::-1]):
            if not isinstance(this, Glob) or not this.exclude:
                continue
            if isinstance(other, Glob) and other.include:
                raise Unsupported("adds globs whose excludes would apply to each other", node)
            # fnmatch's `*` also crosses `/`, so this errs toward flagging.
            if isinstance(other, list) and any(fnmatch.fnmatch(p, x) for p in other for x in this.exclude):
                raise Unsupported("adds paths that the glob's exclude would drop", node)
        include = tuple(p for part in parts for p in (part.include if isinstance(part, Glob) else part))
        exclude = tuple(p for part in parts if isinstance(part, Glob) for p in part.exclude)
        return Glob(include, exclude)
    raise Unsupported("adds values of different types", node)


def read_module_file(source):
    """Returns `(function, kwargs)` for each evaluable top-level call, including
    extension tag calls such as `rust.toolchain(...)`."""
    calls = []
    for stmt in ast.parse(source).body:
        node = stmt.value if isinstance(stmt, (ast.Expr, ast.Assign)) else None
        if not isinstance(node, ast.Call):
            continue
        name = ast.unparse(node.func)
        kwargs = {}
        for keyword in node.keywords:
            try:
                kwargs[keyword.arg] = evaluate(keyword.value, {})
            except Unsupported:
                pass
        calls.append((name, kwargs, stmt.lineno))
    return calls
