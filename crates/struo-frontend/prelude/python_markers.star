_PYPI_NAME_CHARS = "abcdefghijklmnopqrstuvwxyz0123456789-_."
_PYPI_MARKER_VARS = [
    "python_version", "python_full_version", "os_name", "sys_platform",
    "platform_release", "platform_system", "platform_version", "platform_machine",
    "platform_python_implementation", "implementation_name", "implementation_version",
]

def _pypi_name(value):
    name = value.strip().lower()
    if not name or name.strip(_PYPI_NAME_CHARS) or not name[0].isalnum() or not name[-1].isalnum():
        _diagnostic_fail("python.requirement", "requirements", "Invalid PyPI package or extra name: " + value, "Use a package name with optional extras such as requests[socks].")
    return "-".join([part for part in name.replace("_", "-").replace(".", "-").split("-") if part])

def _pypi_marker_error(text):
    _diagnostic_fail("python.marker", "requirements", "Invalid or unsupported Python marker: " + text, "Use a PEP 508 condition such as python_version < '3.12' and sys_platform == 'linux'.")

def _pypi_tokens(text):
    tokens = []
    rest = text.strip()
    for _ in range(min(len(text), 512)):
        if not rest:
            break
        c = rest[0]
        if c in ["'", '"']:
            value, end, rest = rest[1:].partition(c)
            if not end or any([bad in value for bad in ["\n", "\r", "\\", "'", '"', "#"]]):
                _pypi_marker_error(text)
            tokens.append("'" + value + "'")
        elif c in "()":
            tokens.append(c)
            rest = rest[1:]
        else:
            tail = rest.lstrip("<>=!~" if c in "<>=!~" else "abcdefghijklmnopqrstuvwxyz_")
            if tail == rest:
                _pypi_marker_error(text)
            word = rest[:len(rest) - len(tail)]
            if word == "in" and tokens and tokens[-1] == "not":
                tokens[-1] = "not in"
            else:
                tokens.append(word)
            rest = tail
        rest = rest.lstrip()
    if rest or not tokens:
        _pypi_marker_error(text)
    return tokens

# None excludes this edge, an empty string includes it unconditionally, and
# a remaining expression is evaluated against the installation environment.
def _pypi_comparison(left, op, right, extra, text, environment):
    reverse = left.startswith("'")
    key, literal = (right, left) if reverse else (left, right)
    if not literal.startswith("'") or op not in ["==", "!=", "<", "<=", ">", ">=", "~=", "in", "not in"]:
        _pypi_marker_error(text)
    value = literal[1:-1]
    if key == "extra" and extra != None:
        if op in ["==", "!="]:
            match = extra == (_pypi_name(value) if value else "")
            return "" if match == (op == "==") else None
        if op in ["in", "not in"]:
            match = value in extra if reverse else bool(extra) and extra in value
            return "" if match == (op == "in") else None
    if key not in _PYPI_MARKER_VARS:
        _pypi_marker_error(text)
    if op == "~=" and not reverse and key in ["python_version", "python_full_version", "implementation_version"]:
        version = _pypi_marker_release(value)
        if not version or len(version) < 2:
            _pypi_marker_error(text)
        upper = version[:-2] + [version[-2] + 1]
        return _pypi_group([[
            _pypi_compare_fact(key, ">=", literal, environment),
            _pypi_compare_fact(key, "<", "'" + ".".join([str(n) for n in upper]) + "'", environment),
        ]])
    if reverse and op in _PYPI_REVERSE:
        left, op, right = key, _PYPI_REVERSE[op], literal
    if not reverse and key in ["python_version", "python_full_version"] and op in ["in", "not in"]:
        versions = value.replace(",", " ").split()
        size = 2 if key == "python_version" else 3
        if versions and all([len(v.split(".")) == size and _pypi_version(v) for v in versions]):
            terms = [_pypi_compare_fact(left, "==" if op == "in" else "!=", "'" + v + "'", environment) for v in versions]
            return _pypi_group([[term] for term in terms] if op == "in" else [terms])
    # python_version has no patch component: > 3.11 starts at 3.12.
    if key == "python_version" and op in [">", "<="]:
        parts = value.split(".")
        if len(parts) == 2 and all([part.isdigit() for part in parts]):
            op = ">=" if op == ">" else "<"
            right = "'" + parts[0] + "." + str(int(parts[1], 10) + 1) + "'"
    return _pypi_compare_fact(left, op, right, environment)

def _pypi_compare_fact(left, op, right, environment):
    if environment and left in ["python_version", "python_full_version", "implementation_version"] and op in _PYPI_REVERSE:
        implementation = left == "implementation_version"
        if _pypi_floor(environment + [[left, op, right]], implementation) == None:
            return None
        if _pypi_floor(environment + [[left, _PYPI_NEGATE[op], right]], implementation) == None:
            return ""
    for fact in environment:
        known = _pypi_implied(fact, left, op, right)
        if known != None:
            return "" if known else None
    return left + " " + op + " " + right

_PYPI_REVERSE = {"==": "==", "!=": "!=", "<": ">", ">": "<", "<=": ">=", ">=": "<="}
_PYPI_NEGATE = {"==": "!=", "!=": "==", "<": ">=", ">": "<=", "<=": ">", ">=": "<", "in": "not in", "not in": "in"}

# uv compares interpreter markers by their release components, even for 3.13.0rc1.
def _pypi_marker_release(value):
    suffix = value.lstrip("0123456789.")
    if suffix:
        label = suffix.lower().rstrip("0123456789").rstrip(".-_")
        if label not in ["a", "alpha", "b", "beta", "c", "rc", "pre", "preview", "dev", "post", "rev", "r"]:
            return None
        value = value.removesuffix(suffix).rstrip(".")
    return _pypi_version(value)

# Compare both marker spellings on the same half-open patch intervals.
# For example, python_version == '3.12' spans [3.12.0, 3.13.0).
def _pypi_interval(key, op, literal):
    value = literal[1:-1]
    wildcard = op in ["==", "!="] and value.endswith(".*")
    parts = _pypi_marker_release(value[:-2] if wildcard else value)
    if not parts:
        return None
    start = (parts + [0, 0])[:3]
    if wildcard and len(parts) <= 3:
        index = len(parts) - 1
        return (start, start[:index] + [start[index] + 1] + [0] * (2 - index))
    end = start[:2] + [start[2] + 1]
    if key == "python_version":
        end = [start[0], start[1] + 1, 0]
    if any(parts[2:] if key == "python_version" else parts[3:]):
        start = end
    if op in ["<", "<="]:
        return ([], start if op == "<" else end)
    if op in [">", ">="]:
        return (end if op == ">" else start, None)
    return (start, end)

_PYPI_PLATFORM_FACTS = {
    "sys_platform": {
        "'win32'": {"platform_system": "'Windows'", "os_name": "'nt'"},
        "'linux'": {"platform_system": "'Linux'", "os_name": "'posix'"},
        "'darwin'": {"platform_system": "'Darwin'", "os_name": "'posix'"},
    },
    "platform_system": {
        "'Windows'": {"os_name": "'nt'"},
        "'Linux'": {"os_name": "'posix'"},
        "'Darwin'": {"os_name": "'posix'"},
    },
}

# Only prune an edge when the branch proves its marker true or false.
def _pypi_implied(fact, left, op, right):
    key, test, literal = fact
    implied = _PYPI_PLATFORM_FACTS.get(key, {}).get(literal, {}).get(left)
    required = _PYPI_PLATFORM_FACTS.get(left, {}).get(right, {}).get(key)
    if implied and test == "==":
        key, literal = left, implied
    elif required and op in ["==", "!="]:
        if (test == "==" and literal != required) or (test == "!=" and literal == required):
            return op == "!="
    if right == key and test == "==" and op in ["in", "not in"]:
        return (left[1:-1] in literal[1:-1]) == (op == "in")
    versions = ["python_version", "python_full_version"]
    numeric = (key in versions and left in versions) or (key == "implementation_version" and left == key)
    if numeric and test in _PYPI_REVERSE and op in _PYPI_REVERSE:
        known = _pypi_interval(key, test, literal)
        query = _pypi_interval(left, op, right)
        if known and query:
            lo, hi = known
            start, end = query
            if test == "!=":
                if end != None and lo <= start and end <= hi:
                    return op == "!="
            elif (hi != None and hi <= start) or (end != None and end <= lo):
                return op == "!="
            elif start <= lo and (end == None or (hi != None and hi <= end)):
                return op != "!="
            return None
    if left != key:
        return None
    if literal == right:
        if op == test:
            return True
        if op == _PYPI_NEGATE[test]:
            return False
    if test == "==" and op in ["in", "not in"]:
        return (literal[1:-1] in right[1:-1]) == (op == "in")
    if test in ["in", "not in"] and op in ["in", "not in"] and not key.startswith("'"):
        if test == "in" and literal[1:-1] in right[1:-1]:
            return op == "in"
        if test == "not in" and right[1:-1] in literal[1:-1]:
            return op == "not in"
        if key == "sys_platform" and test == "in" and not any([c in right[1:-1] for c in literal[1:-1].elems()]):
            return op == "not in"
    if not numeric and test == "==" and op in ["==", "!="]:
        return (literal == right) == (op == "==")
    return None

def _pypi_split(markers, python_only = False):
    fallback = None
    for marker in sorted(markers):
        if not marker:
            continue
        tokens = _pypi_tokens(marker)
        for i, op in enumerate(tokens):
            if python_only and tokens[i - 1] not in ["python_version", "python_full_version"]:
                continue
            if op in _PYPI_NEGATE:
                split = [[tokens[i - 1], test, tokens[i + 1]] for test in [op, _PYPI_NEGATE[op]]]
                if op in ["==", "!="]:
                    return split
                fallback = fallback or split
    return fallback

def _pypi_possible(terms, environment):
    condition = " and ".join(terms)
    if " and " not in condition:
        return True
    # Test the whole path, including conditions inherited through local extras.
    pending = [(condition, environment)]
    for _ in range(256):
        if not pending:
            return False
        marker, facts = pending.pop()
        split = _pypi_split([marker])
        if not split:
            return True
        for fact in split:
            branch = facts + [fact]
            remaining = _pypi_marker(marker, None, branch)
            if remaining == "":
                return True
            if remaining != None:
                pending.append((remaining, branch))
    _pypi_marker_error(condition)

def _pypi_group(branches):
    alternatives = []
    for terms in branches:
        if None in terms:
            continue
        condition = " and ".join([term for term in terms if term])
        if not condition:
            return ""
        alternatives.append(condition)
    if not alternatives:
        return None
    return alternatives[0] if len(alternatives) == 1 else "(" + " or ".join(alternatives) + ")"

def _pypi_marker(text, extra, environment = []):
    text = text.strip()
    tokens = _pypi_tokens(text)
    stack = []
    branches = [[]]
    operand = True
    i = 0
    for _ in range(len(tokens)):
        if i == len(tokens):
            break
        token = tokens[i]
        i += 1
        if operand:
            if token == "(":
                stack.append(branches)
                branches = [[]]
                continue
            if i + 1 >= len(tokens):
                _pypi_marker_error(text)
            branches[-1].append(_pypi_comparison(token, tokens[i], tokens[i + 1], extra, text, environment))
            i += 2
            operand = False
        elif token == ")" and stack:
            group = _pypi_group(branches)
            branches = stack.pop()
            branches[-1].append(group)
        elif token in ["and", "or"]:
            if token == "or":
                branches.append([])
            operand = True
        else:
            _pypi_marker_error(text)
    if stack or operand:
        _pypi_marker_error(text)
    return _pypi_group(branches)
