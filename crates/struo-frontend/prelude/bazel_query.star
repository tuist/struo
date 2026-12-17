# Pure-Starlark Bazel query language parser and evaluator.
# Supports target patterns (//..., //pkg/..., //pkg:*, //pkg:all, //pkg:name,
# :name, @repo//...), set operators (union/+, intersect/^, except/-),
# grouping, `let`, and query functions (kind, filter, attr, deps, rdeps,
# somepath, allpaths, labels, tests, siblings, buildfiles, visible).

# --- regex matcher ----------------------------------------------------------
# Supports standard Bazel query regexes: literals, `.`, `\d`, `\w`, `\s`, `\x`,
# `[...]`, `[^...]`, `^`, `$`, `(...)`, `|`, `*`, `+`, `?`.

_BAZEL_RE_DIGITS = "0123456789"
_BAZEL_RE_WORD = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_"
_BAZEL_RE_SPACE = " \t\n\r\f\v"

def _bazel_re_parse(pattern):
    state = {"i": 0, "n": len(pattern), "s": pattern}
    node = _bazel_re_alt(state)
    if state["i"] != state["n"]:
        fail("Invalid regex in Bazel query: " + pattern)
    return node

def _bazel_re_alt(state):
    branches = [_bazel_re_seq(state)]
    for _ in range(state["n"] + 1):
        if state["i"] < state["n"] and state["s"][state["i"]] == "|":
            state["i"] += 1
            branches.append(_bazel_re_seq(state))
        else:
            break
    return branches[0] if len(branches) == 1 else ("alt", branches)

def _bazel_re_seq(state):
    items = []
    for _ in range(state["n"] + 1):
        if state["i"] >= state["n"] or state["s"][state["i"]] in [")", "|"]:
            break
        atom = _bazel_re_atom(state)
        if state["i"] < state["n"] and state["s"][state["i"]] in ["*", "+", "?"]:
            quant = state["s"][state["i"]]
            state["i"] += 1
            if state["i"] < state["n"] and state["s"][state["i"]] == "?":
                state["i"] += 1
            atom = ("quant", quant, atom)
        items.append(atom)
    return ("seq", items)

def _bazel_re_atom(state):
    ch = state["s"][state["i"]]
    state["i"] += 1
    if ch == ".":
        return ("dot",)
    if ch == "^":
        return ("bol",)
    if ch == "$":
        return ("eol",)
    if ch == "(":
        if state["i"] + 1 < state["n"] and state["s"][state["i"]:state["i"] + 2] == "?:":
            state["i"] += 2
        inner = _bazel_re_alt(state)
        if state["i"] >= state["n"] or state["s"][state["i"]] != ")":
            fail("Unclosed group in Bazel query regex: " + state["s"])
        state["i"] += 1
        return inner
    if ch == "[":
        negated = False
        if state["i"] < state["n"] and state["s"][state["i"]] == "^":
            negated = True
            state["i"] += 1
        chars = []
        ranges = []
        for _ in range(state["n"] + 1):
            if state["i"] >= state["n"]:
                fail("Unclosed character class in Bazel query regex: " + state["s"])
            c = state["s"][state["i"]]
            state["i"] += 1
            if c == "]" and (chars or ranges):
                break
            if c == "\\" and state["i"] < state["n"]:
                c = state["s"][state["i"]]
                state["i"] += 1
            if state["i"] + 1 < state["n"] and state["s"][state["i"]] == "-" and state["s"][state["i"] + 1] != "]":
                state["i"] += 1
                end = state["s"][state["i"]]
                state["i"] += 1
                ranges.append((c, end))
            else:
                chars.append(c)
        return ("class", negated, "".join(chars), ranges)
    if ch == "\\" and state["i"] < state["n"]:
        esc = state["s"][state["i"]]
        state["i"] += 1
        if esc == "d":
            return ("class", False, _BAZEL_RE_DIGITS, [])
        if esc == "D":
            return ("class", True, _BAZEL_RE_DIGITS, [])
        if esc == "w":
            return ("class", False, _BAZEL_RE_WORD, [])
        if esc == "W":
            return ("class", True, _BAZEL_RE_WORD, [])
        if esc == "s":
            return ("class", False, _BAZEL_RE_SPACE, [])
        if esc == "S":
            return ("class", True, _BAZEL_RE_SPACE, [])
        return ("lit", esc)
    return ("lit", ch)

def _bazel_re_char_match(node, ch):
    kind = node[0]
    if kind == "dot":
        return ch != "\n"
    if kind == "lit":
        return ch == node[1]
    if kind == "class":
        negated, chars, ranges = node[1], node[2], node[3]
        matched = ch in chars or any([lo <= ch and ch <= hi for lo, hi in ranges])
        return (not matched) if negated else matched
    return False

def _bazel_re_step(node, text, positions):
    # Returns the set of reachable end indices in `text` from `positions`.
    kind = node[0]
    if kind in ["dot", "lit", "class"]:
        out = {}
        n = len(text)
        for pos in positions:
            if pos < n and _bazel_re_char_match(node, text[pos]):
                out[pos + 1] = True
        return out
    if kind == "bol":
        return {0: True} if 0 in positions else {}
    if kind == "eol":
        n = len(text)
        return {n: True} if n in positions else {}
    if kind == "seq":
        current = positions
        for item in node[1]:
            if not current:
                return {}
            current = _bazel_re_step(item, text, current)
        return current
    if kind == "alt":
        out = {}
        for branch in node[1]:
            for pos in _bazel_re_step(branch, text, positions):
                out[pos] = True
        return out
    if kind == "quant":
        quant, inner = node[1], node[2]
        if quant == "?":
            out = dict(positions)
            for pos in _bazel_re_step(inner, text, positions):
                out[pos] = True
            return out
        # `*` or `+`
        seen = dict(positions) if quant == "*" else {}
        frontier = dict(positions)
        for _ in range(len(text) + 2):
            following = _bazel_re_step(inner, text, frontier)
            added = {}
            for pos in following:
                if pos not in seen:
                    seen[pos] = True
                    added[pos] = True
            if not added:
                break
            frontier = added
        return seen
    return {}

def _bazel_regex_search(pattern, text):
    node = _bazel_re_parse(pattern)
    # Search: match starting at any index in text.
    starts = {i: True for i in range(len(text) + 1)}
    return bool(_bazel_re_step(node, text, starts))

# --- query lexer & parser ---------------------------------------------------

_BAZEL_QUERY_KEYWORDS = ["union", "intersect", "except", "let", "in"]

def _bazel_query_tokenize(expression):
    tokens = []
    i = 0
    n = len(expression)
    for _ in range(n + 1):
        if i >= n:
            break
        ch = expression[i]
        if ch in " \t\n\r":
            i += 1
            continue
        if ch in ["(", ")", ",", "+", "^", "="]:
            tokens.append(("op", ch))
            i += 1
            continue
        if ch == "-" and (i + 1 >= n or expression[i + 1] in " \t\n\r("):
            tokens.append(("op", "-"))
            i += 1
            continue
        if ch in ['"', "'"]:
            quote = ch
            i += 1
            buf = []
            for _ in range(n + 1):
                if i >= n:
                    fail("Unterminated string in Bazel query: " + expression)
                c = expression[i]
                i += 1
                if c == quote:
                    break
                if c == "\\" and i < n:
                    nxt = expression[i]
                    i += 1
                    buf.append({"n": "\n", "t": "\t", "r": "\r"}.get(nxt, nxt))
                else:
                    buf.append(c)
            tokens.append(("str", "".join(buf)))
            continue
        start = i
        for _ in range(n + 1):
            if i >= n or expression[i] in " \t\n\r(),+^=\"'":
                break
            i += 1
        word = expression[start:i]
        if word in _BAZEL_QUERY_KEYWORDS:
            tokens.append(("kw", word))
        else:
            tokens.append(("word", word))
    return tokens

def _bazel_query_parse(expression):
    tokens = _bazel_query_tokenize(expression)
    state = {"i": 0, "n": len(tokens), "t": tokens, "raw": expression}
    ast = _bazel_query_parse_expr(state)
    if state["i"] != state["n"]:
        fail("Unexpected token in Bazel query `" + expression + "`: " + str(tokens[state["i"]]))
    return ast

def _bazel_query_parse_expr(state):
    if state["i"] < state["n"] and state["t"][state["i"]] == ("kw", "let"):
        state["i"] += 1
        if state["i"] >= state["n"] or state["t"][state["i"]][0] != "word":
            fail("Expected variable name after `let` in Bazel query: " + state["raw"])
        var = state["t"][state["i"]][1]
        state["i"] += 1
        if state["i"] >= state["n"] or state["t"][state["i"]] != ("op", "="):
            fail("Expected `=` in Bazel query `let`: " + state["raw"])
        state["i"] += 1
        value = _bazel_query_parse_expr(state)
        if state["i"] >= state["n"] or state["t"][state["i"]] != ("kw", "in"):
            fail("Expected `in` in Bazel query `let`: " + state["raw"])
        state["i"] += 1
        body = _bazel_query_parse_expr(state)
        return ("let", var, value, body)
    left = _bazel_query_parse_intersect(state)
    for _ in range(state["n"] + 1):
        if state["i"] >= state["n"]:
            break
        tok = state["t"][state["i"]]
        if tok in [("kw", "union"), ("op", "+")]:
            state["i"] += 1
            left = ("union", left, _bazel_query_parse_intersect(state))
        elif tok in [("kw", "except"), ("op", "-")]:
            state["i"] += 1
            left = ("except", left, _bazel_query_parse_intersect(state))
        else:
            break
    return left

def _bazel_query_parse_intersect(state):
    left = _bazel_query_parse_primary(state)
    for _ in range(state["n"] + 1):
        if state["i"] >= state["n"]:
            break
        tok = state["t"][state["i"]]
        if tok in [("kw", "intersect"), ("op", "^")]:
            state["i"] += 1
            left = ("intersect", left, _bazel_query_parse_primary(state))
        else:
            break
    return left

def _bazel_query_parse_primary(state):
    if state["i"] >= state["n"]:
        fail("Unexpected end of Bazel query: " + state["raw"])
    kind, val = state["t"][state["i"]]
    if (kind, val) == ("op", "("):
        state["i"] += 1
        inner = _bazel_query_parse_expr(state)
        if state["i"] >= state["n"] or state["t"][state["i"]] != ("op", ")"):
            fail("Unclosed `(` in Bazel query: " + state["raw"])
        state["i"] += 1
        return inner
    if kind == "word" and state["i"] + 1 < state["n"] and state["t"][state["i"] + 1] == ("op", "("):
        name = val
        state["i"] += 2
        args = []
        if state["i"] < state["n"] and state["t"][state["i"]] != ("op", ")"):
            for _ in range(16):
                args.append(_bazel_query_parse_expr(state))
                if state["i"] < state["n"] and state["t"][state["i"]] == ("op", ","):
                    state["i"] += 1
                    continue
                break
        if state["i"] >= state["n"] or state["t"][state["i"]] != ("op", ")"):
            fail("Unclosed `" + name + "(` in Bazel query: " + state["raw"])
        state["i"] += 1
        return ("call", name, args)
    if kind == "word" and val.startswith("$"):
        state["i"] += 1
        return ("var", val[1:])
    if kind in ["word", "str"]:
        state["i"] += 1
        return ("lit", val)
    fail("Unexpected token in Bazel query `" + state["raw"] + "`: " + val)

# --- query evaluator --------------------------------------------------------

def _bazel_query_split_label(label):
    # Canonical "@@repo//pkg:name" -> (repo, pkg, name)
    if label.startswith("@@"):
        rest = label[2:]
        idx = rest.find("//")
        repo = rest[:idx]
        rest = rest[idx + 2:]
    elif label.startswith("//"):
        repo = ""
        rest = label[2:]
    else:
        return ("", "", label)
    pkg, _, name = rest.partition(":")
    return (repo, pkg, name)

def _bazel_query_display_label(canonical):
    if canonical.startswith("@@//"):
        return canonical[2:]
    return canonical

def _bazel_query_expand_pattern(pattern, graph):
    # `graph` has:
    #   targets: {canonical: {"kind": "rule"|"source"|"output", "rule_kind": str, "attrs": dict, "deps": [canonical], "manual": bool, "package": "@@repo//pkg"}}
    #   repos: {apparent: canonical}
    raw = pattern
    repo = ""
    if raw.startswith("@@"):
        idx = raw.find("//")
        if idx < 0:
            repo = raw[2:]
            rest = ""
        else:
            repo = raw[2:idx]
            rest = raw[idx:]
    elif raw.startswith("@"):
        idx = raw.find("//")
        if idx < 0:
            apparent = raw[1:]
            repo = graph["repos"].get(apparent, apparent)
            rest = ":" + apparent
        else:
            apparent = raw[1:idx]
            repo = graph["repos"].get(apparent, apparent)
            rest = raw[idx:]
    else:
        rest = raw
    if rest == "" or rest == "//..." or rest == "...":
        prefix = ""
        recursive = True
        selector = "all"
    elif rest.startswith("//"):
        body = rest[2:]
        if body == "..." or body.endswith("/..."):
            prefix = body[:-4] if body.endswith("/...") else ""
            recursive = True
            selector = "all"
        elif ":" in body:
            prefix, _, selector = body.partition(":")
            recursive = False
        else:
            prefix = body
            recursive = False
            selector = body.split("/")[-1]
    elif rest.startswith(":"):
        prefix = ""
        recursive = False
        selector = rest[1:]
    else:
        prefix = ""
        recursive = False
        selector = rest
    matched = {}
    for canonical, info in graph["targets"].items():
        t_repo, t_pkg, t_name = _bazel_query_split_label(canonical)
        if t_repo != repo:
            continue
        if recursive:
            if prefix and t_pkg != prefix and not t_pkg.startswith(prefix + "/"):
                continue
            if info["kind"] == "rule":
                matched[canonical] = True
        elif selector in ["all", "all-rules"]:
            if t_pkg == prefix and info["kind"] == "rule":
                matched[canonical] = True
        elif selector in ["*", "all-targets"]:
            if t_pkg == prefix:
                matched[canonical] = True
        else:
            if t_pkg == prefix and t_name == selector:
                matched[canonical] = True
    return matched

def _bazel_query_string_arg(ast):
    if ast[0] == "lit":
        return ast[1]
    fail("Bazel query function expected a string literal argument")

def _bazel_query_target_description(info):
    if info["kind"] == "rule":
        return info["rule_kind"] + " rule"
    if info["kind"] == "source":
        return "source file"
    return "generated file"

def _bazel_query_eval_ast(ast, graph, env):
    op = ast[0]
    if op == "lit":
        return _bazel_query_expand_pattern(ast[1], graph)
    if op == "var":
        if ast[1] not in env:
            fail("Undefined Bazel query variable $" + ast[1])
        return dict(env[ast[1]])
    if op == "let":
        val = _bazel_query_eval_ast(ast[2], graph, env)
        child = dict(env)
        child[ast[1]] = val
        return _bazel_query_eval_ast(ast[3], graph, child)
    if op == "union":
        out = _bazel_query_eval_ast(ast[1], graph, env)
        out.update(_bazel_query_eval_ast(ast[2], graph, env))
        return out
    if op == "intersect":
        left = _bazel_query_eval_ast(ast[1], graph, env)
        right = _bazel_query_eval_ast(ast[2], graph, env)
        return {k: True for k in left if k in right}
    if op == "except":
        left = _bazel_query_eval_ast(ast[1], graph, env)
        right = _bazel_query_eval_ast(ast[2], graph, env)
        return {k: True for k in left if k not in right}
    if op == "call":
        name, args = ast[1], ast[2]
        if name == "kind":
            if len(args) != 2:
                fail("Bazel query kind() requires 2 arguments")
            pattern = _bazel_query_string_arg(args[0])
            items = _bazel_query_eval_ast(args[1], graph, env)
            return {k: True for k in items if _bazel_regex_search(pattern, _bazel_query_target_description(graph["targets"][k]))}
        if name == "filter":
            if len(args) != 2:
                fail("Bazel query filter() requires 2 arguments")
            pattern = _bazel_query_string_arg(args[0])
            items = _bazel_query_eval_ast(args[1], graph, env)
            return {k: True for k in items if _bazel_regex_search(pattern, _bazel_query_display_label(k))}
        if name == "attr":
            if len(args) != 3:
                fail("Bazel query attr() requires 3 arguments")
            attr_name = _bazel_query_string_arg(args[0])
            pattern = _bazel_query_string_arg(args[1])
            items = _bazel_query_eval_ast(args[2], graph, env)
            out = {}
            for k in items:
                info = graph["targets"][k]
                if info["kind"] != "rule":
                    continue
                val = info.get("attrs", {}).get(attr_name)
                if val != None and _bazel_regex_search(pattern, repr(val)):
                    out[k] = True
            return out
        if name == "deps":
            if len(args) not in [1, 2]:
                fail("Bazel query deps() requires 1 or 2 arguments")
            roots = _bazel_query_eval_ast(args[0], graph, env)
            limit = int(_bazel_query_string_arg(args[1])) if len(args) == 2 else 1000000
            visited = dict(roots)
            frontier = list(roots.keys())
            for _ in range(limit):
                if not frontier:
                    break
                nxt = []
                for node in frontier:
                    for dep in graph["targets"].get(node, {}).get("deps", []):
                        if dep in graph["targets"] and dep not in visited:
                            visited[dep] = True
                            nxt.append(dep)
                frontier = nxt
            return visited
        if name == "rdeps":
            if len(args) not in [2, 3]:
                fail("Bazel query rdeps() requires 2 or 3 arguments")
            universe = _bazel_query_eval_ast(args[0], graph, env)
            targets = _bazel_query_eval_ast(args[1], graph, env)
            limit = int(_bazel_query_string_arg(args[2])) if len(args) == 3 else 1000000
            rev = {}
            for node in universe:
                for dep in graph["targets"].get(node, {}).get("deps", []):
                    if dep in universe:
                        rev.setdefault(dep, []).append(node)
            visited = {k: True for k in targets if k in universe}
            frontier = list(visited.keys())
            for _ in range(limit):
                if not frontier:
                    break
                nxt = []
                for node in frontier:
                    for parent in rev.get(node, []):
                        if parent not in visited:
                            visited[parent] = True
                            nxt.append(parent)
                frontier = nxt
            return visited
        if name in ["somepath", "allpaths"]:
            if len(args) != 2:
                fail("Bazel query " + name + "() requires 2 arguments")
            starts = _bazel_query_eval_ast(args[0], graph, env)
            ends = _bazel_query_eval_ast(args[1], graph, env)
            # Forward reachability from starts
            fwd = dict(starts)
            frontier = list(starts.keys())
            for _ in range(len(graph["targets"]) + 1):
                if not frontier:
                    break
                nxt = []
                for node in frontier:
                    for dep in graph["targets"].get(node, {}).get("deps", []):
                        if dep in graph["targets"] and dep not in fwd:
                            fwd[dep] = True
                            nxt.append(dep)
                frontier = nxt
            # Reverse reachability from ends within fwd
            rev = {}
            for node in fwd:
                for dep in graph["targets"].get(node, {}).get("deps", []):
                    if dep in fwd:
                        rev.setdefault(dep, []).append(node)
            reachable = {k: True for k in ends if k in fwd}
            frontier = list(reachable.keys())
            for _ in range(len(fwd) + 1):
                if not frontier:
                    break
                nxt = []
                for node in frontier:
                    for parent in rev.get(node, []):
                        if parent not in reachable:
                            reachable[parent] = True
                            nxt.append(parent)
                frontier = nxt
            if name == "allpaths" or not reachable:
                return reachable
            # Pick one deterministic shortest path from any start in reachable to an end
            out = {}
            for start in sorted(starts.keys()):
                if start not in reachable:
                    continue
                cur = start
                out[cur] = True
                for _ in range(len(reachable) + 1):
                    if cur in ends:
                        return out
                    nxt_nodes = [d for d in sorted(graph["targets"].get(cur, {}).get("deps", [])) if d in reachable and d not in out]
                    if not nxt_nodes:
                        break
                    cur = nxt_nodes[0]
                    out[cur] = True
            return out
        if name == "labels":
            if len(args) != 2:
                fail("Bazel query labels() requires 2 arguments")
            attr_name = _bazel_query_string_arg(args[0])
            items = _bazel_query_eval_ast(args[1], graph, env)
            out = {}
            for k in items:
                info = graph["targets"][k]
                if info["kind"] != "rule":
                    continue
                val = info.get("attrs", {}).get(attr_name)
                if type(val) == "string" and val in graph["targets"]:
                    out[val] = True
                elif type(val) == "list":
                    for item in val:
                        if type(item) == "string" and item in graph["targets"]:
                            out[item] = True
            return out
        if name == "tests":
            if len(args) != 1:
                fail("Bazel query tests() requires 1 argument")
            items = _bazel_query_eval_ast(args[0], graph, env)
            out = {}
            pending = list(items.keys())
            seen = {}
            for _ in range(len(graph["targets"]) + 1):
                if not pending:
                    break
                nxt = []
                for k in pending:
                    if k in seen:
                        continue
                    seen[k] = True
                    info = graph["targets"].get(k)
                    if info == None or info["kind"] != "rule":
                        continue
                    if info["rule_kind"] == "test_suite":
                        suite_tests = list(info.get("attrs", {}).get("tests") or [])
                        if not suite_tests:
                            # Empty test_suite.tests selects all non-manual tests in the same package.
                            pkg = info["package"]
                            for candidate, cinfo in graph["targets"].items():
                                if cinfo["kind"] == "rule" and cinfo["package"] == pkg and cinfo["rule_kind"].endswith("_test") and not cinfo.get("manual"):
                                    suite_tests.append(candidate)
                        filters = info.get("attrs", {}).get("tags") or []
                        nxt.extend([test for test in suite_tests if _bazel_suite_keeps(graph["targets"].get(test), filters)])
                    elif info["rule_kind"].endswith("_test"):
                        out[k] = True
                pending = nxt
            return out
        if name == "siblings":
            if len(args) != 1:
                fail("Bazel query siblings() requires 1 argument")
            items = _bazel_query_eval_ast(args[0], graph, env)
            pkgs = {graph["targets"][k]["package"]: True for k in items}
            return {k: True for k, info in graph["targets"].items() if info["package"] in pkgs}
        if name == "buildfiles":
            if len(args) != 1:
                fail("Bazel query buildfiles() requires 1 argument")
            items = _bazel_query_eval_ast(args[0], graph, env)
            pkgs = {graph["targets"][k]["package"]: True for k in items}
            return {k: True for k, info in graph["targets"].items() if info["kind"] == "source" and info["package"] in pkgs and (k.endswith(":BUILD") or k.endswith(":BUILD.bazel"))}
        if name == "visible":
            if len(args) != 2:
                fail("Bazel query visible() requires 2 arguments")
            return _bazel_query_eval_ast(args[1], graph, env)
        fail("Unsupported Bazel query function: " + name + "()")
    fail("Unknown Bazel query AST node: " + str(op))

def _bazel_query_evaluate(expression, graph):
    ast = _bazel_query_parse(expression)
    matched = _bazel_query_eval_ast(ast, graph, {})
    return sorted(matched.keys())

# Whether a test_suite with `filters` as its tags keeps the target `info`:
# a test needs every positive tag and no `-` tag, and its `size` counts as a
# tag. Nested suites are kept; their own tags filter their tests.
def _bazel_suite_keeps(info, filters):
    if info == None or info.get("rule_kind") == "test_suite":
        return True
    attrs = info.get("attrs") or {}
    tags = list(attrs.get("tags") or [])
    if info.get("rule_kind", "").endswith("_test"):
        tags.append(attrs.get("size") or "medium")
    for tag in filters:
        if tag.startswith("-"):
            if tag[1:] in tags:
                return False
        elif tag.removeprefix("+") not in tags:
            return False
    return True
