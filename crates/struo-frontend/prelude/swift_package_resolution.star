def _swiftpm_solver_candidate_key(candidate):
    version = _swiftpm_parse_version(candidate.get("version") or "")
    if version == None:
        return ([], 0, [], candidate.get("branch") or "", candidate.get("revision") or "", candidate.get("path") or "", candidate.get("location") or "")
    identifiers = [(0, int(part)) if part.isdigit() else (1, part) for part in version["pre"]]
    return (version["core"], 0 if identifiers else 1, identifiers, candidate["version"], candidate.get("revision") or "", "", candidate.get("location") or "")

def _swiftpm_solver_requirement_rank(requirement):
    if "unversioned" in requirement:
        return 2
    return 1 if "branch" in requirement or "revision" in requirement else 0

def _swiftpm_solver_requirements(requirements):
    rank = max([_swiftpm_solver_requirement_rank(edge["requirement"]) for edge in requirements])
    return [edge for edge in requirements if _swiftpm_solver_requirement_rank(edge["requirement"]) == rank]

def _swiftpm_solver_satisfies(candidate, requirements):
    requirements = _swiftpm_solver_requirements(requirements)
    references = []
    for edge in requirements:
        requirement = edge["requirement"]
        for key in ["branch", "revision"]:
            if key in requirement:
                references.append((key, requirement[key]))
        if "unversioned" in requirement:
            if not candidate.get("path") or _xcode_normalize_path(candidate["path"]) != _xcode_normalize_path(requirement["unversioned"]):
                return False
        elif not _swiftpm_pin_satisfies(candidate, requirement):
            return False
        elif requirement.get("kind") == "registry" and candidate.get("kind") != "registry":
            return False
        elif candidate.get("kind") == "registry" and requirement.get("location"):
            return False
    return not references or all([reference == references[0] for reference in references])

def _swiftpm_solver_locked(candidate, locked):
    if locked == None:
        return False
    if locked.get("location") and candidate.get("location") and _swiftpm_canonical_location(locked["location"]) != _swiftpm_canonical_location(candidate["location"]):
        return False
    if locked.get("version"):
        return candidate.get("version") == locked["version"]
    return all([(candidate.get(key) or "") == (locked.get(key) or "") for key in ["path", "revision", "branch"]])

def _swiftpm_solver_candidates(candidates, requirements, locked):
    compatible = [candidate for candidate in candidates if candidate.get("available", True) and _swiftpm_solver_satisfies(candidate, requirements)]
    ordered = sorted(compatible, key = _swiftpm_solver_candidate_key, reverse = True)
    preferred = []
    remaining = []
    for candidate in ordered:
        if _swiftpm_solver_locked(candidate, locked):
            preferred.append(candidate)
        else:
            remaining.append(candidate)
    return preferred + remaining

def _swiftpm_solver_backtrack(selected, decisions):
    for _ in range(len(decisions)):
        decision = decisions[-1]
        decision["index"] += 1
        identity = decision["identity"]
        if decision["index"] < len(decision["candidates"]):
            selected[identity] = decision["candidates"][decision["index"]]
            return True
        selected.pop(identity)
        decisions.pop()
    return False

# Missing candidate lists and manifests suspend the solve. Callers acquire the
# requested immutable metadata and replay, rather than treating guesses as pins.
def _swiftpm_resolve_versions(roots, packages, pins = [], max_decisions = 100000, batch_locked = "exact", unvisited = None):
    locked = {pin["identity"].lower(): pin for pin in pins}
    exact = {edge["identity"].lower(): edge["requirement"]["exact"] for edge in roots if edge["requirement"].get("exact")}
    selected = {}
    decisions = []
    for _ in range(max_decisions):
        conflict = None
        requests = [{"kind": "manifest", "identity": identity, "pin": selected[identity]} for identity in sorted(selected) if "dependencies" not in selected[identity] and "manifest" not in selected[identity]]
        if requests:
            return {"status": "metadata", "requests": requests}
        traits = _swiftpm_resolution_traits(roots, selected)
        requirements = {}
        for edge in roots:
            requirements.setdefault(edge["identity"].lower(), []).append(edge)
        requests = []
        for identity in sorted(selected):
            candidate = selected[identity]
            edges = _swiftpm_resolution_manifest_edges(candidate["manifest"], root = candidate.get("root", False), enabled_traits = traits[identity]) if "manifest" in candidate else candidate["dependencies"]
            for edge in edges:
                rank = _swiftpm_solver_requirement_rank(edge["requirement"])
                if (candidate.get("version") and rank) or (not candidate.get("path") and rank == 2):
                    conflict = {"identity": identity, "requirements": [edge]}
                    break
                requirements.setdefault(edge["identity"].lower(), []).append(edge)
            if conflict != None:
                break
        if conflict != None:
            if _swiftpm_solver_backtrack(selected, decisions):
                continue
            return {"status": "conflict", "conflict": conflict}

        for identity in sorted(selected):
            if not _swiftpm_solver_satisfies(selected[identity], requirements[identity]):
                conflict = {"identity": identity, "requirements": requirements[identity]}
                break
        if conflict != None:
            if _swiftpm_solver_backtrack(selected, decisions):
                continue
            return {"status": "conflict", "conflict": conflict}

        pending = [identity for identity in sorted(requirements) if identity not in selected]
        if not pending:
            return {"status": "resolved", "pins": [dict(selected[identity], identity = identity) for identity in sorted(selected)], "traits": traits}

        ranks = {identity: _swiftpm_solver_requirement_rank(_swiftpm_solver_requirements(requirements[identity])[0]["requirement"]) for identity in pending}
        rank = max(ranks.values())
        pending = [identity for identity in pending if ranks[identity] == rank]
        choices = {}
        for identity in pending:
            if identity not in packages:
                requests.append({"kind": "versions", "identity": identity, "requirements": requirements[identity]})
                continue
            choices[identity] = _swiftpm_solver_candidates(packages[identity], requirements[identity], locked.get(identity))
            if not choices[identity]:
                conflict = {"identity": identity, "requirements": requirements[identity]}
                break
        if conflict != None:
            if _swiftpm_solver_backtrack(selected, decisions):
                continue
            return {"status": "conflict", "conflict": conflict}
        if requests:
            return {"status": "metadata", "requests": requests}

        identity = pending[0]
        for other in pending[1:]:
            other_count = 1 if _swiftpm_solver_locked(choices[other][0], locked.get(other)) else len(choices[other])
            current_count = 1 if _swiftpm_solver_locked(choices[identity][0], locked.get(identity)) else len(choices[identity])
            if other_count < current_count:
                identity = other
        # Even exact siblings can exceed the combined input budget. Retry a
        # failed batch with only the solver's next choice.
        for other in (pending if batch_locked else []):
            pin = choices[other][0]
            if "manifest" in pin or "dependencies" in pin or pin.get("kind") != "remoteSourceControl":
                continue
            if _swiftpm_solver_locked(pin, locked.get(other)) and pin.get("revision") and pin["revision"] == locked[other].get("revision"):
                if other != identity and (other not in exact or exact[other] != pin.get("version")):
                    if batch_locked != "all" or not pin.get("version"):
                        continue
                requests.append({"kind": "manifest", "identity": other, "pin": pin})
        if len(requests) > 1 and requests[0]["identity"] == identity:
            return {"status": "metadata", "requests": requests, "speculative": True}
        decisions.append({"identity": identity, "candidates": choices[identity], "index": 0})
        selected[identity] = choices[identity][0]
        if unvisited and identity in unvisited and {k: v for k, v in selected[identity].items() if k != "manifest"} == unvisited[identity]:
            unvisited.pop(identity)
    return {"status": "limit", "decisions": max_decisions}
