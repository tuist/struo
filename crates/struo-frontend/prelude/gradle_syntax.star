def _gradle_syntax_tokens(source, path):
    if len(source) > 1048576:
        _gradle_dsl_fail(path, "Script exceeds the one mebibyte input budget")
    result = []
    word = ""
    quote = None
    quoted = ""
    escaped = False
    comment = None
    skip = False
    line = 1
    for index in range(len(source)):
        character = source[index]
        following = source[index + 1:index + 2]
        if character == "\n":
            line += 1
        if skip:
            skip = False
            continue
        if comment == "line":
            if character != "\n":
                continue
            comment = None
        if comment == "block":
            if character == "*" and following == "/":
                comment = None
                skip = True
            continue
        if quote:
            if escaped:
                replacements = {"n": "\n", "r": "\r", "t": "\t", "b": "\b", "f": "\f", "\\": "\\", "'": "'", '"': '"', "$": "\x00$"}
                if character not in replacements:
                    _gradle_dsl_fail(path + ":" + str(line), "Unsupported string escape")
                quoted += replacements[character]
                escaped = False
            elif character == "\\" and quote != "`":
                escaped = True
            elif character == quote:
                result.append({"kind": "identifier" if quote == "`" else "string", "text": quoted, "interpolate": quote == '"', "line": line})
                quote = None
                quoted = ""
            elif character in ["\n", "\r"]:
                _gradle_dsl_fail(path + ":" + str(line), "Multiline strings are not implemented")
            else:
                quoted += character
            continue
        if character in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$":
            word += character
            if len(word) > 8192:
                _gradle_dsl_fail(path + ":" + str(line), "Identifier exceeds its token budget")
            continue
        if word:
            result.append({"kind": "number" if word.isdigit() else "identifier", "text": word, "line": line})
            word = ""
        if character == "/" and following in ["/", "*"]:
            comment = "line" if following == "/" else "block"
            skip = True
        elif character in ["'", '"', "`"]:
            if character == "'" and path.endswith(".kts"):
                _gradle_dsl_fail(path + ":" + str(line), "Kotlin character literals are not string values")
            quote = character
        elif character in " \t\r":
            continue
        elif character in "\n{}()[],;.:=+-*/!?<>&|":
            pair = character + following
            if pair in ["==", "!=", "<=", ">=", "&&", "||", "?:", "?.", "->", "+=", "-="]:
                result.append({"kind": "symbol", "text": pair, "line": line})
                skip = True
            else:
                result.append({"kind": "symbol", "text": character, "line": line})
        else:
            _gradle_dsl_fail(path + ":" + str(line), "Unsupported token `" + character + "`")
        if len(result) > 65536:
            _gradle_dsl_fail(path, "Script exceeds the token budget")
    if quote or comment == "block":
        _gradle_dsl_fail(path, "Unterminated string or comment")
    if word:
        result.append({"kind": "number" if word.isdigit() else "identifier", "text": word, "line": line})
    return result

def _gradle_syntax_split(tokens, delimiter, path):
    groups = []
    start = 0
    stack = []
    pairs = {")": "(", "]": "["}
    for index, token in enumerate(tokens):
        text = token["text"]
        if token["kind"] != "symbol":
            continue
        if text in ["(", "["]:
            stack.append(text)
        elif text in pairs:
            if not stack or stack.pop() != pairs[text]:
                _gradle_dsl_fail(path, "Unmatched expression delimiter")
        elif text == delimiter and not stack:
            groups.append(tokens[start:index])
            start = index + 1
    if stack:
        _gradle_dsl_fail(path, "Unclosed expression delimiter")
    groups.append(tokens[start:])
    if delimiter == "," and len(groups) > 1 and not groups[-1]:
        groups.pop()
    return groups

def _gradle_syntax_arguments(arguments, path):
    named = []
    positional = []
    delimiter = "=" if path.endswith(".kts") else ":"
    for argument in arguments:
        parts = _gradle_syntax_split(argument, delimiter, path)
        if len(parts) == 1:
            positional.append(argument)
        elif len(parts) == 2 and len(parts[0]) == 1 and parts[0][0]["kind"] == "identifier":
            named.append((parts[0][0]["text"], parts[1]))
        else:
            _gradle_dsl_fail(path, "Named arguments require identifier keys and one value")
    if named and path.endswith(".kts") and positional:
        _gradle_dsl_fail(path, "Mixed Kotlin named and positional arguments are not implemented")
    if len({name: True for name, _ in named}) != len(named):
        _gradle_dsl_fail(path, "Duplicate named argument")
    nodes = [{} for _ in positional]
    work = [(node, value) for node, value in zip(nodes, positional)]
    if named:
        children = [{} for _ in named]
        nodes.insert(0, {"kind": "namedArguments", "keys": [name for name, _ in named], "items": children})
        work.extend([(node, value) for node, (_, value) in zip(children, named)])
    return nodes, work

def _gradle_syntax_expression(tokens, path):
    root = {}
    work = [(root, tokens)]
    budget = 0
    precedence = {"?:": 1, "||": 2, "&&": 3, "==": 4, "!=": 4, "<": 5, ">": 5, "<=": 5, ">=": 5, "+": 6, "-": 6, "*": 7, "/": 7}
    for _ in range(65536):
        if not work:
            return root
        node, segment = work.pop()
        segment = [token for token in segment if token["text"] != "\n" or token["kind"] != "symbol"]
        budget += len(segment)
        if not segment or budget > 1048576:
            _gradle_dsl_fail(path, "Empty expression or expression work budget exceeded")
        depth = 0
        top = []
        for index, token in enumerate(segment):
            if token["kind"] != "symbol":
                continue
            text = token["text"]
            if text in ["(", "["]:
                if depth == 0:
                    top.append(index)
                depth += 1
            elif text in [")", "]"]:
                depth -= 1
            elif depth == 0:
                top.append(index)
            if depth < 0:
                _gradle_dsl_fail(path, "Unmatched expression delimiter")
        if depth:
            _gradle_dsl_fail(path, "Unclosed expression delimiter")
        operators = [(precedence[segment[index]["text"]], -index, index) for index in top if index and segment[index]["text"] in precedence and (segment[index]["text"] != "-" or segment[index - 1]["text"] not in precedence)]
        if operators:
            _, _, index = sorted(operators)[0]
            left = {}
            right = {}
            node.update({"kind": "binary", "operator": segment[index]["text"], "left": left, "right": right})
            work.extend([(right, segment[index + 1:]), (left, segment[:index])])
            continue
        if segment[0]["text"] in ["!", "-"] and segment[0]["kind"] == "symbol":
            child = {}
            node.update({"kind": "unary", "operator": segment[0]["text"], "value": child})
            work.append((child, segment[1:]))
            continue
        dots = [index for index in top if segment[index]["text"] in [".", "?."]]
        if dots and dots[-1] == len(segment) - 2 and segment[-1]["kind"] == "identifier":
            receiver = {}
            node.update({"kind": "member", "receiver": receiver, "name": segment[-1]["text"], "safe": segment[dots[-1]]["text"] == "?."})
            work.append((receiver, segment[:dots[-1]]))
            continue
        calls = [index for index in top if segment[index]["text"] == "("]
        if calls and segment[-1]["text"] == ")":
            index = calls[-1]
            if index == 0:
                work.append((node, segment[1:-1]))
                continue
            callee = {}
            arguments = _gradle_syntax_split(segment[index + 1:-1], ",", path) if segment[index + 1:-1] else []
            children, argument_work = _gradle_syntax_arguments(arguments, path)
            node.update({"kind": "call", "callee": callee, "arguments": children})
            work.extend(argument_work)
            work.append((callee, segment[:index]))
            continue
        if segment[0]["text"] == "[" and segment[-1]["text"] == "]":
            if path.endswith(".kts"):
                _gradle_dsl_fail(path, "Kotlin list creation requires listOf, not a Groovy list literal")
            entries = _gradle_syntax_split(segment[1:-1], ",", path) if segment[1:-1] else []
            children = [{} for entry in entries]
            node.update({"kind": "list", "items": children})
            work.extend([(child, entry) for child, entry in zip(children, entries)])
            continue
        if len(segment) == 1:
            token = segment[0]
            text = token["text"]
            if token["kind"] == "number":
                node.update({"kind": "literal", "value": int(text)})
            elif token["kind"] == "string":
                node.update({"kind": "string", "value": text, "interpolate": token["interpolate"]})
            elif text in ["true", "false", "null"]:
                node.update({"kind": "literal", "value": {"true": True, "false": False, "null": None}[text]})
            elif token["kind"] == "identifier":
                node.update({"kind": "name", "name": text})
            else:
                _gradle_dsl_fail(path, "Unsupported expression token: " + text)
            continue
        _gradle_dsl_fail(path, "Unsupported expression: " + " ".join([token["text"] for token in segment]))
    _gradle_dsl_fail(path, "Expression exceeds the evaluation budget")

def _gradle_syntax_program(source, path):
    root = []
    stack = [{"body": root, "header": [], "delimiters": []}]
    pairs = {")": "(", "]": "["}
    for token in _gradle_syntax_tokens(source, path) + [{"kind": "symbol", "text": ";", "line": 0}]:
        frame = stack[-1]
        text = token["text"]
        if token["kind"] == "symbol" and text in ["(", "["]:
            frame["delimiters"].append(text)
        elif token["kind"] == "symbol" and text in pairs:
            if not frame["delimiters"] or frame["delimiters"].pop() != pairs[text]:
                _gradle_dsl_fail(path, "Unmatched expression delimiter")
        if token["kind"] == "symbol" and text == "{":
            if frame["delimiters"]:
                _gradle_dsl_fail(path + ":" + str(token["line"]), "Closures inside parenthesized arguments are not implemented")
            node = {"tokens": frame["header"], "body": [], "line": token["line"]}
            if not node["tokens"] or len(stack) >= 64:
                _gradle_dsl_fail(path, "Anonymous or excessively nested block")
            frame["body"].append(node)
            frame["header"] = []
            stack.append({"body": node["body"], "header": [], "delimiters": []})
        elif token["kind"] == "symbol" and (text == "}" or (text in [";", "\n"] and not frame["delimiters"])):
            if frame["header"]:
                frame["body"].append({"tokens": frame["header"], "body": None, "line": frame["header"][0]["line"]})
                frame["header"] = []
            if text == "}":
                if frame["delimiters"] or len(stack) == 1:
                    _gradle_dsl_fail(path, "Unmatched block delimiter")
                stack.pop()
        elif text != "\n" or token["kind"] != "symbol":
            frame["header"].append(token)
    if len(stack) != 1 or stack[0]["delimiters"]:
        _gradle_dsl_fail(path, "Unclosed block or expression")
    return root
