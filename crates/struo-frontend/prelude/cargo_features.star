def _cargo_feature_definitions(features, optional, budget):
    hidden = {}
    definitions = {}
    if not _cargo_solver_spend(budget, len(features) + len(optional)):
        return None
    for name, values in features.items():
        if not _cargo_solver_spend(budget, len(name) + len(values)):
            return None
        for value in values:
            if not _cargo_solver_spend(budget, len(value)):
                return None
            if value.startswith("dep:") and "/" not in value:
                hidden[value.removeprefix("dep:")] = True
        definitions[name] = list(values)
    for alias in optional:
        if not _cargo_solver_spend(budget, len(alias) + 1):
            return None
        if alias not in hidden and alias not in definitions:
            definitions[alias] = ["dep:" + alias]
    return definitions

def _cargo_feature_closure(package, requested, default_features = True, budget = None, active_slots = None, definitions = None):
    budget = [100000] if budget == None else budget
    dependencies = package.get("dependencies") or []
    optional = {}
    active_optional = {}
    aliases = {}
    if not _cargo_solver_spend(budget, len(dependencies) + len(requested)):
        return _cargo_solver_failure("limit", package, "Cargo feature activation exhausted its work budget")
    for value in requested:
        if not _cargo_solver_spend(budget, len(value)):
            return _cargo_solver_failure("limit", package, "Cargo feature activation exhausted its work budget")
    for alias in package.get("inactive_dependency_aliases", []):
        if not _cargo_solver_spend(budget, 1 + len(alias)):
            return _cargo_solver_failure("limit", package, "Cargo feature activation exhausted its work budget")
        aliases[alias] = True
    for dependency in dependencies:
        alias = dependency.get("alias", dependency["name"])
        if not _cargo_solver_spend(budget, len(alias) + len(dependency.get("features") or [])):
            return _cargo_solver_failure("limit", package, "Cargo feature activation exhausted its work budget")
        for value in dependency.get("features") or []:
            if not _cargo_solver_spend(budget, len(value)):
                return _cargo_solver_failure("limit", package, "Cargo feature activation exhausted its work budget")
        aliases[alias] = True
        if dependency.get("optional", False):
            optional[alias] = True
            if active_slots == None or dependency.get("slot") in active_slots:
                active_optional[alias] = True
    # Definitions depend only on the package, so a package reactivated with more features reuses them.
    key = _cargo_solver_identity(package) if definitions != None else None
    features = definitions.get(key) if key != None else None
    if features == None:
        features = _cargo_feature_definitions(package.get("features") or {}, optional, budget)
        if features == None:
            return _cargo_solver_failure("limit", package, "Cargo feature activation exhausted its work budget")
        if key != None:
            definitions[key] = features
    pending = list(requested) + (["default"] if default_features and "default" in features else [])
    visited = {}
    enabled = {}
    active = {}
    forwarded = {}
    for _ in range(max(0, budget[0]) + 1):
        if not pending:
            selected = []
            for dependency in dependencies:
                alias = dependency.get("alias", dependency["name"])
                if (active_slots == None or dependency.get("slot") in active_slots) and (not dependency.get("optional", False) or alias in active):
                    dep_features = dependency.get("features") or []
                    extra_features = forwarded.get(alias)
                    if extra_features:
                        combined = sorted(_unique(dep_features + extra_features)) if dep_features else sorted(_unique(extra_features))
                    elif dep_features:
                        combined = sorted(_unique(dep_features))
                    else:
                        combined = []
                    selected.append(dict(dependency, features = combined))
            return {"status": "resolved", "features": sorted(enabled), "dependencies": selected}
        value = pending.pop()
        if not _cargo_solver_spend(budget, 1 + len(value)):
            break
        if value in visited:
            continue
        visited[value] = True
        if value.startswith("dep:"):
            alias = value.removeprefix("dep:")
            if "/" in alias or alias not in optional:
                return _cargo_solver_failure("conflict", package, "feature `" + value + "` does not name an optional dependency")
            active[alias] = True
        elif "/" in value:
            alias, _, feature = value.partition("/")
            weak = alias.endswith("?")
            alias = alias.removesuffix("?") if weak else alias
            if alias not in aliases or not feature or "/" in feature:
                return _cargo_solver_failure("conflict", package, "invalid dependency feature `" + value + "`")
            forwarded.setdefault(alias, []).append(feature)
            if not weak and alias in active_optional:
                active[alias] = True
                if alias in features:
                    pending.append(alias)
        else:
            if value not in features:
                return _cargo_solver_failure("conflict", package, "package has no feature `" + value + "`")
            enabled[value] = True
            pending.extend(features[value])
    return _cargo_solver_failure("limit", package, "Cargo feature activation exhausted its work budget")
