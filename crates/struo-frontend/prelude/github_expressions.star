# GitHub Actions expressions, evaluated in Starlark.
#
# Starlark has no recursion, so an expression is compiled to postfix
# operations and evaluated on a stack. Values that need the job's machine,
# such as hashFiles, are reported as pending instead of being guessed.

_GITHUB_LETTERS = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_"
_GITHUB_DIGITS = "0123456789"
_GITHUB_PRECEDENCE = {"!": 7, "<": 6, "<=": 6, ">": 6, ">=": 6, "==": 5, "!=": 5, "&&": 4, "||": 3}
_GITHUB_NAN = float("nan")
_GITHUB_STATUS_FUNCTIONS = ["success", "failure", "always", "cancelled"]

def _github_error(message):
    return {"$error": message}

def _github_is_error(value):
    return type(value) == "dict" and "$error" in value

def _github_tokenize(text):
    tokens = []
    skip = 0
    for start in range(len(text)):
        if start < skip:
            continue
        char = text[start]
        if char in " \t\r\n":
            continue
        end = start + 1
        if char == "'":
            value = ""
            closed = False
            for index in range(start + 1, len(text)):
                if index < end:
                    continue
                if text[index] == "'":
                    if index + 1 < len(text) and text[index + 1] == "'":
                        value += "'"
                        end = index + 2
                        continue
                    end = index + 1
                    closed = True
                    break
                value += text[index]
                end = index + 1
            if not closed:
                fail("unterminated string in expression: " + text)
            tokens.append(("literal", value))
        elif char in _GITHUB_DIGITS or (char in "-+." and end < len(text) and text[end] in _GITHUB_DIGITS and (not tokens or tokens[-1][0] == "op")):
            for index in range(end, len(text)):
                if text[index] not in _GITHUB_DIGITS + ".xabcdefABCDEF":
                    break
                end = index + 1
            tokens.append(("literal", _github_number(text[start:end])))
        elif char in _GITHUB_LETTERS:
            for index in range(end, len(text)):
                if text[index] not in _GITHUB_LETTERS + _GITHUB_DIGITS + "-":
                    break
                end = index + 1
            tokens.append(("name", text[start:end]))
        elif text[start:start + 2] in ["&&", "||", "==", "!=", "<=", ">="]:
            end = start + 2
            tokens.append(("op", text[start:end]))
        elif char in "()[],.!<>*":
            tokens.append(("op", char))
        else:
            fail("unexpected `" + char + "` in expression: " + text)
        skip = end
    return tokens

# Shunting yard. Property access binds tightest, so it is emitted at once.
def _github_compile(text):
    tokens = _github_tokenize(text)
    output = []
    stack = []
    skip = 0
    after_value = False
    for index in range(len(tokens)):
        if index < skip:
            continue
        kind, value = tokens[index]
        following = tokens[index + 1] if index + 1 < len(tokens) else ("end", "")
        if kind == "literal":
            output.append(("push", value))
            after_value = True
        elif kind == "name":
            lowered = value.lower()
            if following == ("op", "("):
                stack.append(["call", lowered, 0 if index + 2 < len(tokens) and tokens[index + 2] == ("op", ")") else 1])
                skip = index + 2
                after_value = False
            else:
                if lowered in ["true", "false", "null"]:
                    output.append(("push", {"true": True, "false": False, "null": None}[lowered]))
                elif lowered == "nan":
                    output.append(("push", _GITHUB_NAN))
                else:
                    output.append(("context", lowered))
                after_value = True
        elif value == "." and after_value:
            if following == ("op", "*"):
                output.append(("star", None))
            elif following[0] == "name":
                output.append(("push", following[1]))
                output.append(("get", None))
            else:
                fail("expected a property name in expression: " + text)
            skip = index + 2
        elif value == "[":
            if following == ("op", "*"):
                output.append(("star", None))
                skip = index + 3
            else:
                stack.append(["[", None, 0])
                after_value = False
        elif value == "(":
            stack.append(["(", None, 0])
            after_value = False
        elif value in [")", "]", ","]:
            opened = None
            for _ in range(len(stack)):
                if stack[-1][0] in ["(", "[", "call"]:
                    opened = stack[-1]
                    break
                output.append(("apply", stack.pop()[1]))
            if opened == None:
                fail("unbalanced `" + value + "` in expression: " + text)
            if value == ",":
                opened[2] += 1
                after_value = False
            else:
                stack.pop()
                if opened[0] == "call":
                    output.append(("call", (opened[1], opened[2])))
                elif opened[0] == "[":
                    output.append(("get", None))
                after_value = True
        else:
            if value != "!":
                for _ in range(len(stack)):
                    if stack[-1][0] != "op" or _GITHUB_PRECEDENCE[stack[-1][1]] < _GITHUB_PRECEDENCE[value]:
                        break
                    output.append(("apply", stack.pop()[1]))
            stack.append(["op", value, 0])
            after_value = False
    for _ in range(len(stack)):
        entry = stack.pop()
        if entry[0] != "op":
            fail("unbalanced expression: " + text)
        output.append(("apply", entry[1]))
    return output

def _github_number(text):
    text = text.strip()
    if not text:
        return 0
    if text.lower().startswith("0x"):
        return int(text[2:], 16)
    digits = text[1:] if text[0] in "+-" else text
    if digits.isdigit():
        return int(text)
    parts = digits.split(".")
    if len(parts) == 2 and (parts[0] + parts[1]).isdigit():
        return float(text)
    return None

def _github_to_number(value):
    if value == None:
        return 0
    if type(value) == "bool":
        return 1 if value else 0
    if type(value) == "string":
        return _github_number(value)
    if type(value) in ["int", "float"] and str(value) != "nan":
        return value
    return None

def _github_to_text(value):
    if value == None:
        return ""
    if type(value) == "bool":
        return "true" if value else "false"
    if type(value) == "float" and str(value) == "nan":
        return "NaN"
    if type(value) == "float" and value == int(value):
        return str(int(value))
    if type(value) == "dict":
        return "Object"
    if type(value) == "list":
        return "Array"
    return str(value)

def _github_truthy(value):
    if type(value) == "float" and str(value) == "nan":
        return False
    return type(value) in ["dict", "list"] or value not in [None, False, 0, 0.0, ""]

def _github_equal(left, right):
    if type(left) == "string" and type(right) == "string":
        return left.lower() == right.lower()
    if type(left) in ["dict", "list"] or type(right) in ["dict", "list"]:
        return False
    left, right = _github_to_number(left), _github_to_number(right)
    return left != None and right != None and left == right

def _github_less(left, right):
    if type(left) == "string" and type(right) == "string":
        return left.lower() < right.lower()
    left, right = _github_to_number(left), _github_to_number(right)
    return left != None and right != None and left < right

def _github_property(value, key):
    if type(value) == "dict" and "$filter" in value:
        found = [_github_property_plain(item, key) for item in value["$filter"]]
        return {"$filter": [item for item in found if item != None]}
    return _github_property_plain(value, key)

def _github_property_plain(value, key):
    if type(value) == "dict":
        name = _github_to_text(key)
        if name in value:
            return value[name]
        lowered = name.lower()
        for candidate in value:
            if candidate.lower() == lowered:
                return value[candidate]
        return None
    if type(value) == "list":
        index = _github_to_number(key)
        if index != None and index >= 0 and index < len(value):
            return value[int(index)]
    return None

def _github_settle(value):
    return value["$filter"] if type(value) == "dict" and "$filter" in value else value

# json_encode is compact, while toJSON is indented and keeps key order, which
# matters to workflows that hash or compare its text. Rebuilt on a stack.
def _github_pretty(value):
    text = ""
    work = [("value", value, "")]
    for _ in range(1000000):
        if not work:
            break
        kind, item, indent = work.pop()
        if kind == "text":
            text += item
        elif type(item) in ["dict", "list"] and item:
            opening, closing = ("{", "}") if type(item) == "dict" else ("[", "]")
            inner = indent + "  "
            queued = [("text", opening + "\n", "")]
            entries = list(item.items()) if type(item) == "dict" else [(None, entry) for entry in item]
            for position, (key, entry) in enumerate(entries):
                queued.append(("text", inner + (json_encode(key) + ": " if key != None else ""), ""))
                queued.append(("value", entry, inner))
                queued.append(("text", ",\n" if position + 1 < len(entries) else "\n", ""))
            queued.append(("text", indent + closing, ""))
            work.extend(reversed(queued))
        elif type(item) == "float":
            text += _github_to_text(item)
        else:
            text += json_encode(item)
    return text

def _github_format(arguments):
    template = _github_to_text(arguments[0])
    result = ""
    skip = 0
    for index in range(len(template)):
        if index < skip:
            continue
        pair = template[index:index + 2]
        if pair in ["{{", "}}"]:
            result += pair[0]
            skip = index + 2
        elif template[index] == "{":
            end = template.find("}", index)
            number = template[index + 1:end]
            if end < 0 or not number.isdigit() or int(number) + 1 >= len(arguments):
                return _github_error("invalid format string `" + template + "`")
            result += _github_to_text(arguments[int(number) + 1])
            skip = end + 1
        else:
            result += template[index]
    return result

def _github_call(name, arguments, env):
    if name in _GITHUB_STATUS_FUNCTIONS:
        status = env["status"]
        if name == "always":
            return True
        return status == {"success": "success", "failure": "failure", "cancelled": "cancelled"}[name]
    if name == "hashfiles":
        key = json_encode([_github_to_text(argument) for argument in arguments])
        if key not in env["hashes"]:
            env["pending"].append(key)
            return ""
        return env["hashes"][key]
    if name == "contains":
        if type(arguments[0]) == "list":
            return any([_github_equal(item, arguments[1]) for item in arguments[0]])
        if type(arguments[0]) == "dict":
            return False
        return _github_to_text(arguments[1]).lower() in _github_to_text(arguments[0]).lower()
    if name == "startswith":
        return _github_to_text(arguments[0]).lower().startswith(_github_to_text(arguments[1]).lower())
    if name == "endswith":
        return _github_to_text(arguments[0]).lower().endswith(_github_to_text(arguments[1]).lower())
    if name == "format":
        return _github_format(arguments)
    if name == "join":
        separator = _github_to_text(arguments[1]) if len(arguments) > 1 else ","
        items = arguments[0] if type(arguments[0]) == "list" else [arguments[0]]
        return separator.join([_github_to_text(item) for item in items])
    if name == "tojson":
        return _github_pretty(arguments[0])
    if name == "fromjson":
        decoded = json_decode(_github_to_text(arguments[0]), capture_errors = True)
        return _github_error("fromJSON: " + str(decoded["error"])) if decoded["error"] else decoded["value"]
    if name == "case":
        for index in range(0, len(arguments) - 1, 2):
            if _github_truthy(arguments[index]):
                return arguments[index + 1]
        return arguments[-1]
    return _github_error("unknown function `" + name + "`")

# `env` holds contexts, the job status, known file hashes, and a `pending`
# list that collects hashes the machine still has to compute.
def _github_evaluate(text, env):
    stack = []
    for operation, value in _github_compile(text):
        if operation == "push":
            stack.append(value)
        elif operation == "context":
            if value in env["contexts"]:
                stack.append(env["contexts"][value])
            else:
                stack.append(_github_error("the `" + value + "` context is not available here"))
        elif operation == "star":
            item = _github_settle(stack.pop())
            stack.append({"$filter": list(item.values()) if type(item) == "dict" else item if type(item) == "list" else []})
        elif operation == "get":
            key = stack.pop()
            item = stack.pop()
            stack.append(item if _github_is_error(item) else key if _github_is_error(key) else _github_property(item, key))
        elif operation == "call":
            name, count = value
            arguments = [_github_settle(argument) for argument in stack[len(stack) - count:]]
            stack = stack[:len(stack) - count]
            failed = [argument for argument in arguments if _github_is_error(argument)]
            stack.append(failed[0] if failed else _github_call(name, arguments, env))
        elif value == "!":
            item = stack.pop()
            stack.append(item if _github_is_error(item) else not _github_truthy(item))
        else:
            right = stack.pop()
            left = stack.pop()
            # An operand that is not chosen cannot fail the expression.
            if _github_is_error(left):
                stack.append(left)
            elif value == "&&":
                stack.append(right if _github_truthy(left) else left)
            elif value == "||":
                stack.append(left if _github_truthy(left) else right)
            elif _github_is_error(right):
                stack.append(right)
            elif value == "==":
                stack.append(_github_equal(left, right))
            elif value == "!=":
                stack.append(not _github_equal(left, right))
            elif value == "<":
                stack.append(_github_less(left, right))
            elif value == ">":
                stack.append(_github_less(right, left))
            elif value == "<=":
                stack.append(_github_less(left, right) or _github_equal(left, right))
            else:
                stack.append(_github_less(right, left) or _github_equal(left, right))
    result = _github_settle(stack[0])
    if _github_is_error(result):
        fail("`" + text.strip() + "`: " + result["$error"])
    return result

# Splits a template into (is_expression, text) parts. `}}` inside a quoted
# string does not end an expression.
def _github_expression_parts(text):
    parts = []
    position = 0
    for _ in range(len(text) + 1):
        start = text.find("${{", position)
        if start < 0:
            break
        quoted = False
        end = -1
        for index in range(start + 3, len(text) - 1):
            if text[index] == "'":
                quoted = not quoted
            elif not quoted and text[index:index + 2] == "}}":
                end = index
                break
        if end < 0:
            fail("unterminated expression in: " + text)
        if start > position:
            parts.append((False, text[position:start]))
        parts.append((True, text[start + 3:end]))
        position = end + 2
    if position < len(text):
        parts.append((False, text[position:]))
    return parts

def _github_interpolate(value, env):
    if type(value) != "string" or "${{" not in value:
        return value
    parts = _github_expression_parts(value)
    if len(parts) == 1 and parts[0][0]:
        return _github_evaluate(parts[0][1], env)
    return "".join([_github_to_text(_github_evaluate(text, env)) if expression else text for expression, text in parts])

# Interpolates every string of a JSON value, without recursion: paths are
# visited breadth first and written back into a copy.
def _github_interpolate_tree(value, env):
    if type(value) not in ["dict", "list"]:
        return _github_interpolate(value, env)
    root = [value]
    work = [(root, 0)]
    for _ in range(1000000):
        if not work:
            break
        holder, key = work.pop()
        item = _github_interpolate(holder[key], env)
        if type(item) == "dict":
            item = {_github_to_text(_github_interpolate(name, env)): entry for name, entry in item.items()}
            work.extend([(item, name) for name in item])
        elif type(item) == "list":
            item = list(item)
            work.extend([(item, index) for index in range(len(item))])
        holder[key] = item
    return root[0]

# A condition without a status function also requires success.
def _github_condition(value, env):
    if value in [None, ""]:
        return env["status"] == "success"
    if type(value) == "bool":
        return value and env["status"] == "success"
    text = value if type(value) == "string" else _github_to_text(value)
    checks_status = False
    for expression, part in _github_expression_parts(text) if "${{" in text else [(True, text)]:
        if expression:
            tokens = _github_tokenize(part)
            for index in range(len(tokens) - 1):
                if tokens[index][0] == "name" and tokens[index][1].lower() in _GITHUB_STATUS_FUNCTIONS and tokens[index + 1] == ("op", "("):
                    checks_status = True
    if not checks_status and env["status"] != "success":
        return False
    return _github_truthy(_github_interpolate(text, env) if "${{" in text else _github_evaluate(text, env))
