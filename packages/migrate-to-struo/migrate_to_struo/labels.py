"""Turns Bazel labels into Struo target references and visibility entries.

Struo has no `//` label grammar: a target is `package/name` from the
workspace root, or `./name` inside its own package.
"""

PLATFORM_CONDITIONS = {
    "@platforms//os:linux": "linux",
    "@platforms//os:macos": "macos",
    "@platforms//os:osx": "macos",
    "@platforms//os:windows": "windows",
    "@platforms//os:android": "android",
    "@platforms//os:ios": "ios",
    "@platforms//cpu:x86_64": "x86_64",
    "@platforms//cpu:aarch64": "aarch64",
    "@platforms//cpu:arm64": "aarch64",
    "//conditions:default": "default",
}


class LabelError(Exception):
    pass


def split_label(label, package):
    """Returns `(package, name)` for a label in the main repository."""
    if label.startswith("@@//") or label.startswith("@//"):
        label = label[label.index("//") :]
    elif label.startswith("@"):
        raise LabelError(f"`{label}` points at external repository `{label.split('//')[0]}`")
    if label.startswith("//"):
        pkg, _, name = label[2:].partition(":")
        return pkg, name or pkg.rsplit("/", 1)[-1]
    return package, label.lstrip(":")


def to_target_ref(label, package):
    pkg, name = split_label(label, package)
    if pkg == package:
        return f"./{name}"
    return f"{pkg}/{name}" if pkg else name


def to_visibility(entries, package, groups=None):
    """Returns Struo visibility entries, or `None` when the target is public.
    `groups` maps `(package, name)` to each package_group's arguments."""
    out = []
    for entry in entries:
        if entry == "//visibility:public":
            return None
        if entry == "//visibility:private":
            out.append("private")
            continue
        pkg, name = split_label(entry, package)
        if name == "__pkg__":
            out.append(f"package:{pkg}" if pkg != package else "private")
        elif name == "__subpackages__":
            out.append(f"subtree:{pkg}")
        elif (pkg, name) in (groups or {}):
            expanded = _group_entries((pkg, name), groups, set())
            if expanded is None:
                return None
            out += expanded
        else:
            raise LabelError(f"`{entry}` is neither a package nor a package_group in this workspace")
    # An empty Struo list means public; an empty Bazel grant means private.
    return list(dict.fromkeys(out)) or ["private"]


def _group_entries(key, groups, seen):
    """Struo visibility entries for one package_group and the groups it includes."""
    if key in seen:
        return []
    seen.add(key)
    kwargs = groups[key]
    out = []
    # Check exclusions first: `//...` alone would otherwise make it public.
    for spec in kwargs.get("packages", []):
        if spec.startswith("-"):
            raise LabelError(f"package_group `//{key[0]}:{key[1]}` excludes `{spec[1:]}`; Struo visibility cannot exclude")
    for spec in kwargs.get("packages", []):
        if spec in ("public", "//..."):
            return None
        if spec == "private":
            continue
        if not spec.startswith("//"):
            raise LabelError(f"package_group `//{key[0]}:{key[1]}` names `{spec}` outside this workspace")
        path = spec[2:]
        out.append(f"subtree:{path[:-4]}" if path.endswith("/...") else f"package:{path}")
    for include in kwargs.get("includes", []):
        included = split_label(include, key[0])
        if included not in groups:
            raise LabelError(f"package_group `//{key[0]}:{key[1]}` includes unknown group `{include}`")
        nested = _group_entries(included, groups, seen)
        if nested is None:
            return None
        out += nested
    return out


INCOMPATIBLE = "@platforms//:incompatible"
FLAG_RULES = ("bool_flag", "string_flag", "int_flag")


def constraint_token(label, package, targets):
    """The Struo token for a constraint value: a built-in OS or CPU token,
    `incompatible`, or the name of a `constraint_value` in this workspace."""
    if label == INCOMPATIBLE:
        return "incompatible"
    if label in PLATFORM_CONDITIONS and label != "//conditions:default":
        return PLATFORM_CONDITIONS[label]
    key = split_label(label, package)
    found = (targets or {}).get(key)
    if found is None or found[1].function != "constraint_value":
        raise LabelError(f"`{label}` is not a constraint value Struo knows or one declared in this workspace")
    return key[1]


def flag_token(label, value, package, targets):
    """`name=value` for a skylib flag declared in this workspace, else `None`."""
    try:
        key = split_label(label, package)
    except LabelError:
        return None
    found = (targets or {}).get(key)
    if found is None or found[0] not in FLAG_RULES:
        return None
    value = str(value).lower() if found[0] == "bool_flag" else str(value)
    return f"{key[1]}={value}"


def setting_token(name, kwargs, package="", targets=None):
    """Returns `(token, bazel_flags, match_all)` for a `config_setting`.

    Built-in platform tokens give `bazel_flags = None`. A setting on
    constraint values and skylib flags becomes a Struo `config_setting` with
    `match_all`. Anything else becomes a plain token that `--config token=`
    turns on where Bazel passed `bazel_flags`."""
    constraints = kwargs.get("constraint_values", [])
    flag_values = kwargs.get("flag_values", {})
    others = [key for key in ("values", "define_values") if kwargs.get(key)]
    if constraints and not others and not flag_values and all(c in PLATFORM_CONDITIONS for c in constraints):
        tokens = [PLATFORM_CONDITIONS[c] for c in constraints]
        tokens.sort(key=lambda t: t not in ("linux", "macos", "windows", "android", "ios"))
        return "-".join(tokens), None, None
    flag_tokens = [flag_token(k, v, package, targets) for k, v in flag_values.items()]
    if not others and all(flag_tokens) and (constraints or flag_tokens):
        match_all = [constraint_token(c, package, targets) for c in constraints] + flag_tokens
        return name, [], match_all
    if constraints:
        raise LabelError(f"config_setting `{name}` mixes platform constraints with flags that are not skylib flags; Struo tokens cannot express both")
    flags = [f"--{k}={v}" for k, v in kwargs.get("values", {}).items()]
    flags += [f"--define={k}={v}" for k, v in kwargs.get("define_values", {}).items()]
    flags += [f"--{k.lstrip('/')}={v}" for k, v in flag_values.items()]
    return name, flags, None
