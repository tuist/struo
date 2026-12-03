def _gradle_eval_method(receiver, name):
    return {"_gradle_value": "method", "receiver": receiver, "name": name}

def _gradle_eval_truth(value, path):
    if path.endswith(".kts") and type(value) != "bool":
        _gradle_dsl_fail(path, "Kotlin conditions require Boolean operands")
    if type(value) not in ["bool", "NoneType", "string", "int", "list", "dict"]:
        _gradle_dsl_fail(path, "Truth conversion is not implemented for this value")
    return bool(value)

def _gradle_eval_lookup(environment, name, receiver, state):
    for scope in reversed(environment):
        if name in scope:
            return scope[name]["value"]
    if name == "listOf" and state["path"].endswith(".kts"):
        return _gradle_eval_method({"_gradle_value": "builtins"}, name)
    return state["operation"](state, "get", receiver, name, [], None)

def _gradle_eval_interpolation(value, path):
    pieces = []
    literal = ""
    skip = 0
    for index in range(len(value)):
        if index < skip:
            continue
        character = value[index]
        if character == "\x00" and value[index + 1:index + 2] == "$":
            literal += "$"
            skip = index + 2
            continue
        if character != "$":
            literal += character
            continue
        if literal:
            pieces.append({"kind": "literal", "value": literal})
            literal = ""
        start = index + 1
        end = start
        if value[start:start + 1] == "{":
            start += 1
            end = value.find("}", start)
            if end < 0:
                _gradle_dsl_fail(path, "Unclosed string interpolation")
            skip = end + 1
        else:
            for cursor in range(start, len(value)):
                if value[cursor] not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.":
                    break
                end = cursor + 1
            skip = end
        if end == start:
            _gradle_dsl_fail(path, "String dollar sign must be escaped or introduce an expression")
        pieces.append(_gradle_syntax_expression(_gradle_syntax_tokens(value[start:end], path), path))
    if literal:
        pieces.append({"kind": "literal", "value": literal})
    return pieces

def _gradle_eval_binary(operator, left, right, path):
    if operator == "+":
        if type(left) != type(right) or type(left) not in ["string", "int", "list"]:
            _gradle_dsl_fail(path, "Addition requires matching string, integer or list operands")
        result = left + right
        if type(result) in ["string", "list"] and len(result) > 65536:
            _gradle_dsl_fail(path, "Expression result exceeds its value budget")
        return result
    if operator in ["-", "*", "/"]:
        if type(left) != "int" or type(right) != "int":
            _gradle_dsl_fail(path, "Arithmetic requires integer operands")
        if operator == "-":
            return left - right
        if operator == "*":
            return left * right
        if right == 0:
            _gradle_dsl_fail(path, "Division by zero")
        if not path.endswith(".kts"):
            _gradle_dsl_fail(path, "Groovy decimal division is not implemented")
        quotient = (left if left >= 0 else -left) // (right if right >= 0 else -right)
        return quotient if (left < 0) == (right < 0) else -quotient
    if operator == "==":
        return left == right
    if operator == "!=":
        return left != right
    if operator in ["<", ">", "<=", ">="]:
        if type(left) != type(right) or type(left) not in ["string", "int"]:
            _gradle_dsl_fail(path, "Comparison requires matching string or integer operands")
        if operator == "<":
            return left < right
        if operator == ">":
            return left > right
        if operator == "<=":
            return left <= right
        return left >= right
    _gradle_dsl_fail(path, "Unsupported binary operator: " + operator)

def _gradle_eval_expression(expression, environment, receiver, state, closure = None):
    work = [{"node": expression, "stage": "enter", "values": []}]
    path = state["path"]
    for _ in range(65536):
        state["steps"] += 1
        if state["steps"] > 262144:
            _gradle_dsl_fail(path, "Configuration exceeds the evaluation step budget")
        frame = work[-1]
        node = frame["node"]
        kind = node["kind"]
        if frame["stage"] == "enter":
            frame["stage"] = "children"
            if kind == "literal":
                frame["result"] = node["value"]
            elif kind == "name":
                frame["result"] = _gradle_eval_lookup(environment, node["name"], receiver, state)
            elif kind == "string":
                if not node["interpolate"] or "$" not in node["value"]:
                    frame["result"] = node["value"].replace("\x00$", "$")
                else:
                    frame["children"] = _gradle_eval_interpolation(node["value"], path)
            elif kind == "binary":
                frame["children"] = [node["left"]]
            elif kind == "member":
                frame["children"] = [node["receiver"]]
            elif kind == "unary":
                frame["children"] = [node["value"]]
            elif kind in ["list", "namedArguments"]:
                frame["children"] = node["items"]
            elif kind == "call":
                frame["children"] = [node["callee"]] + node["arguments"]
            else:
                _gradle_dsl_fail(path, "Unknown expression node: " + kind)
        children = frame.get("children", [])
        if kind == "call" and frame["values"] and frame["values"][0] == None and node["callee"]["kind"] == "member" and node["callee"]["safe"]:
            frame["result"] = None
            children = []
        if len(frame["values"]) < len(children):
            work.append({"node": children[len(frame["values"])], "stage": "enter", "values": []})
            continue
        values = frame["values"]
        if "result" not in frame:
            if kind == "binary":
                operator = node["operator"]
                left = values[0]
                truth = _gradle_eval_truth(left, path) if operator in ["&&", "||"] else None
                present = left != None if path.endswith(".kts") else bool(left)
                short = (operator == "&&" and not truth) or (operator == "||" and truth) or (operator == "?:" and present)
                if short:
                    frame["result"] = truth if operator in ["&&", "||"] else left
                elif len(values) == 1:
                    frame["children"].append(node["right"])
                    continue
                elif operator in ["&&", "||"]:
                    frame["result"] = _gradle_eval_truth(values[1], path)
                elif operator == "?:":
                    frame["result"] = values[1]
                else:
                    frame["result"] = _gradle_eval_binary(operator, left, values[1], path)
            elif kind == "member":
                if values[0] == None and node["safe"]:
                    frame["result"] = None
                else:
                    frame["result"] = state["operation"](state, "get", values[0], node["name"], [], None)
            elif kind == "call":
                method = values[0]
                if type(method) == "dict" and method.get("_gradle_value") == "method":
                    owner = method["receiver"]
                    name = method["name"]
                else:
                    owner = method
                    name = "invoke"
                if type(owner) == "dict" and owner.get("_gradle_value") == "builtins" and name == "listOf":
                    if closure != None and frame == work[0]:
                        _gradle_dsl_fail(path, "listOf does not accept a trailing configuration closure")
                    if any([type(value) == "dict" and value.get("_gradle_value") == "namedArguments" for value in values[1:]]):
                        _gradle_dsl_fail(path, "Named listOf varargs are not implemented")
                    frame["result"] = list(values[1:])
                else:
                    frame["result"] = state["operation"](state, "call", owner, name, values[1:], closure if frame == work[0] else None)
            elif kind == "list":
                frame["result"] = list(values)
            elif kind == "namedArguments":
                frame["result"] = {"_gradle_value": "namedArguments", "values": dict(zip(node["keys"], values))}
            elif kind == "string":
                if any([type(value) not in ["string", "int", "bool", "NoneType"] for value in values]):
                    _gradle_dsl_fail(path, "String interpolation requires scalar values; object string conversion is not implemented")
                frame["result"] = "".join(["null" if value == None else "true" if value == True and type(value) == "bool" else "false" if value == False and type(value) == "bool" else str(value) for value in values])
            elif kind == "unary":
                value = values[0]
                if node["operator"] == "!":
                    frame["result"] = not _gradle_eval_truth(value, path)
                elif node["operator"] == "-" and type(value) == "int":
                    frame["result"] = -value
                else:
                    _gradle_dsl_fail(path, "Invalid unary operand")
        value = frame["result"]
        work.pop()
        if not work:
            return value
        work[-1]["values"].append(value)
    _gradle_dsl_fail(path, "Expression exceeds the evaluation budget")

def _gradle_eval_command(tokens, path, block):
    if not tokens:
        _gradle_dsl_fail(path, "Empty statement")
    boundary = 1
    for index in range(1, len(tokens), 2):
        if index + 1 < len(tokens) and tokens[index]["text"] == "." and tokens[index + 1]["kind"] == "identifier":
            boundary = index + 2
        else:
            break
    if boundary < len(tokens) and tokens[boundary]["text"] != "(" and tokens[boundary]["text"] not in ["+", "-", "==", "!=", "&&", "||", "?:"]:
        if path.endswith(".kts"):
            _gradle_dsl_fail(path, "Command-style calls do not belong to Kotlin DSL")
        arguments, pending = _gradle_syntax_arguments(_gradle_syntax_split(tokens[boundary:], ",", path), path)
        for node, argument in pending:
            node.update(_gradle_syntax_expression(argument, path))
        return {"kind": "call", "callee": _gradle_syntax_expression(tokens[:boundary], path), "arguments": arguments}
    expression = _gradle_syntax_expression(tokens, path)
    if block and expression["kind"] in ["name", "member"]:
        return {"kind": "call", "callee": expression, "arguments": []}
    return expression

def _gradle_eval_closure(body, environment, path):
    parameters = None
    if body:
        parts = _gradle_syntax_split(body[0]["tokens"], "->", path)
        if len(parts) > 2:
            _gradle_dsl_fail(path, "Invalid closure parameter list")
        if len(parts) == 2:
            parameters = []
            for entry in _gradle_syntax_split(parts[0], ",", path):
                if len(entry) != 1 or entry[0]["kind"] != "identifier":
                    _gradle_dsl_fail(path, "Only named, untyped closure parameters are implemented")
                parameters.append(entry[0]["text"])
            if len(parameters) != len({name: True for name in parameters}):
                _gradle_dsl_fail(path, "Duplicate closure parameters")
            first = dict(body[0], tokens = parts[1])
            body = ([first] if parts[1] else []) + body[1:]
    return {"body": body, "environment": list(environment), "parameters": parameters}

def _gradle_eval_schedule(state, closure, receiver, arguments = [], deferred = False, priority = 0):
    if closure == None:
        _gradle_dsl_fail(state["path"], "Configuration operation requires a closure")
    state["deferred" if deferred else "execute"].append({"closure": closure, "receiver": receiver, "arguments": arguments, "priority": priority})

def _gradle_eval_priority(effect):
    return effect.get("priority", 0)

def _gradle_eval_effect_frame(effect, path):
    closure = effect["closure"]
    parameters = closure.get("parameters")
    arguments = effect.get("arguments", [])
    bindings = dict(effect.get("bindings", {}))
    if parameters != None:
        if len(parameters) != len(arguments):
            _gradle_dsl_fail(path, "Closure argument count does not match its parameter list")
        bindings.update({name: value for name, value in zip(parameters, arguments)})
    elif len(arguments) == 1:
        bindings["it"] = arguments[0]
    elif arguments:
        _gradle_dsl_fail(path, "Multiple closure arguments require named parameters")
    return {"body": closure["body"], "index": 0, "receiver": effect["receiver"], "environment": closure["environment"] + [{name: {"value": value, "mutable": False} for name, value in bindings.items()}]}

def _gradle_eval_program(program, operation, receiver, bindings = {}, context = {}, effects = [], deferred_before = None):
    state = dict(context)
    state.update({"operation": operation, "steps": context.get("steps", 0), "execute": list(effects), "deferred": list(context.get("deferred") or [])})
    environment = [{name: {"value": value, "mutable": False} for name, value in bindings.items()}]
    work = [{"body": program, "index": 0, "receiver": receiver, "environment": environment}]
    for _ in range(262144):
        if state["execute"]:
            effects = list(state["execute"])
            state["execute"].clear()
            for effect in reversed(effects):
                work.append(_gradle_eval_effect_frame(effect, state["path"]))
        if not work:
            if state["deferred"]:
                ordered = sorted(state["deferred"], key = _gradle_eval_priority)
                if deferred_before != None and _gradle_eval_priority(ordered[0]) >= deferred_before:
                    return state
                state["deferred"] = ordered[1:]
                state["execute"].append(ordered[0])
                continue
            return state
        frame = work[-1]
        if frame["index"] == len(frame["body"]):
            work.pop()
            continue
        statement = frame["body"][frame["index"]]
        frame["index"] += 1
        tokens = statement["tokens"]
        scope = frame["environment"]
        current = frame["receiver"]
        closure = _gradle_eval_closure(statement["body"], scope, state["path"]) if statement["body"] != None else None
        state["location"] = state["path"] + ":" + str(statement["line"])
        if len(tokens) >= 4 and tokens[0]["text"] in ["val", "var"] and tokens[2]["text"] == "by":
            if not state["path"].endswith(".kts") or len(tokens) != 4 or tokens[1]["kind"] != "identifier" or tokens[3]["text"] not in ["getting", "creating"]:
                _gradle_dsl_fail(state["location"], "Unsupported delegated declaration")
            name = tokens[1]["text"]
            if name in scope[-1]:
                _gradle_dsl_fail(state["location"], "Duplicate local declaration: " + name)
            value = operation(state, "call", current, tokens[3]["text"], [name], closure)
            scope[-1][name] = {"value": value, "mutable": tokens[0]["text"] == "var"}
            continue
        if tokens[0]["text"] == "if":
            condition = _gradle_eval_expression(_gradle_syntax_expression(tokens[1:], state["path"]), scope, current, state)
            condition = _gradle_eval_truth(condition, state["path"])
            if closure == None:
                _gradle_dsl_fail(state["path"], "If requires a block")
            alternate = frame["body"][frame["index"]] if frame["index"] < len(frame["body"]) else None
            if alternate and [token["text"] for token in alternate["tokens"]] == ["else"]:
                frame["index"] += 1
                if not condition:
                    closure = _gradle_eval_closure(alternate["body"], scope, state["path"])
            elif not condition:
                continue
            state["execute"].append({"closure": closure, "receiver": current})
            continue
        assignments = _gradle_syntax_split(tokens, "+=", state["path"])
        compound = len(assignments) != 1
        if not compound:
            assignments = _gradle_syntax_split(tokens, "=", state["path"])
        if len(assignments) == 2:
            left, right = assignments
            declaration = left[0]["text"] in ["val", "var", "def"]
            if declaration:
                if compound:
                    _gradle_dsl_fail(state["path"], "Local declarations cannot use compound assignment")
                left = left[1:]
            target = _gradle_syntax_expression(left, state["path"])
            cell = None
            owner = current
            if target["kind"] == "name":
                name = target["name"]
                if not declaration:
                    for layer in reversed(scope):
                        if name in layer:
                            cell = layer[name]
                            break
                if cell != None and not cell["mutable"]:
                    _gradle_dsl_fail(state["path"], "Cannot reassign immutable local: " + name)
            elif target["kind"] == "member" and not declaration:
                if target["safe"]:
                    _gradle_dsl_fail(state["path"], "Safe-call assignment is not implemented")
                owner = _gradle_eval_expression(target["receiver"], scope, current, state)
                name = target["name"]
            else:
                _gradle_dsl_fail(state["path"], "Assignment requires a local or member")
            previous = cell["value"] if cell != None else operation(state, "get", owner, name, [], None) if compound else None
            value = _gradle_eval_expression(_gradle_syntax_expression(right, state["path"]), scope, current, state, closure)
            if compound:
                if type(previous) == "list":
                    added = value if type(value) == "list" else [value]
                    if len(previous) + len(added) > 65536:
                        _gradle_dsl_fail(state["path"], "Collection result exceeds its value budget")
                    if cell == None:
                        previous.extend(added)
                        value = previous
                    else:
                        value = previous + added
                else:
                    value = _gradle_eval_binary("+", previous, value, state["path"])
            if declaration:
                if name in scope[-1]:
                    _gradle_dsl_fail(state["path"], "Duplicate local declaration: " + name)
                if (tokens[0]["text"] == "def") == state["path"].endswith(".kts"):
                    _gradle_dsl_fail(state["path"], "Local declaration does not belong to this DSL")
                scope[-1][name] = {"value": value, "mutable": tokens[0]["text"] != "val"}
            elif cell != None:
                cell["value"] = value
            else:
                operation(state, "set", owner, name, [value], None)
            continue
        if len(assignments) != 1:
            _gradle_dsl_fail(state["path"], "Chained assignment is unsupported")
        expression = _gradle_eval_command(tokens, state["path"], closure != None)
        _gradle_eval_expression(expression, scope, current, state, closure)
    _gradle_dsl_fail(state["path"], "Configuration exceeds the evaluation step budget")
