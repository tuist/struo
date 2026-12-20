_BAZEL_BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
_BAZEL_BASE64_INDEX = {_BAZEL_BASE64[i]: i for i in range(64)}
_BAZEL_HEX = "0123456789abcdef"
_BAZEL_DIGEST_HEX_LENGTHS = {"sha1": 40, "sha256": 64, "sha384": 96, "sha512": 128, "blake3": 64}
_BAZEL_HTTP_RULES = ["http_archive", "http_file", "http_jar"]

def _bazel_is_hex(value, length):
    return len(value) == length and all([ch in _BAZEL_HEX for ch in value.lower().elems()])

def _bazel_integrity_digest(integrity):
    # Bazel's repository cache names entries by algorithm and lowercase hex,
    # while registries and http rules spell checksums as SRI strings.
    if type(integrity) == "dict":
        for algorithm, value in integrity.items():
            if _bazel_is_hex(value, _BAZEL_DIGEST_HEX_LENGTHS.get(algorithm, -1)):
                return {"algorithm": algorithm, "hex": value.lower()}
        return None
    parts = (integrity or "").split("-", 1)
    expected = _BAZEL_DIGEST_HEX_LENGTHS.get(parts[0])
    if expected == None or len(parts) != 2:
        return None
    encoded = parts[1]
    unpadded = encoded.rstrip("=")
    padding = len(encoded) - len(unpadded)
    remainder = len(unpadded) % 4
    if remainder == 1 or (padding and (remainder not in [2, 3] or padding != 4 - remainder)):
        return None
    bits = 0
    width = 0
    out = []
    for ch in unpadded.elems():
        index = _BAZEL_BASE64_INDEX.get(ch)
        if index == None:
            return None
        bits = ((bits << 6) | index) & 0xFFFF
        width += 6
        if width >= 8:
            width -= 8
            byte = (bits >> width) & 0xFF
            out.append(_BAZEL_HEX[byte >> 4] + _BAZEL_HEX[byte & 15])
    digest = "".join(out)
    return {"algorithm": parts[0], "hex": digest} if len(digest) == expected else None

def _bazel_pin(kind, name, urls, digest, canonical_id = ""):
    if digest["algorithm"] == "blake3":
        fail("Unsupported Bazel acquisition checksum blake3 for " + name + "; the shared downloader does not support it yet")
    return {
        "kind": kind,
        "name": name,
        "urls": urls,
        "algorithm": digest["algorithm"],
        "hex": digest["hex"],
        "canonical_ids": [canonical_id] if canonical_id else [],
    }

def _bazel_merge_pins(pins):
    # One repository cache entry per content hash. Every canonical id that
    # pinned the same bytes gets its own marker, exactly as Bazel records them.
    merged = {}
    for pin in pins:
        key = pin["algorithm"] + "/" + pin["hex"]
        prior = merged.get(key)
        if prior == None:
            merged[key] = dict(pin)
            continue
        prior["urls"] = _unique(prior["urls"] + pin["urls"])
        prior["canonical_ids"] = sorted({cid: True for cid in prior["canonical_ids"] + pin["canonical_ids"]}.keys())
    return [merged[key] for key in sorted(merged.keys())]

def _bazel_factor_matches(factor, host):
    if factor == "general":
        return True
    for part in factor.split(","):
        key, _, value = part.partition(":")
        if host.get(key) != value:
            return False
    return True

def _bazel_repo_rule(spec):
    rule = spec.get("repoRuleId")
    if rule == None:
        rule = (spec.get("bzlFile") or "") + "%" + (spec.get("ruleClassName") or "")
    bzl, _, name = rule.partition("%")
    if bzl.lstrip("@") != "bazel_tools//tools/build_defs/repo:http.bzl" or name not in _BAZEL_HTTP_RULES:
        return None
    return name

def _bazel_encode_repo_attribute(value):
    kind = type(value)
    if value == None or kind == "bool":
        return value
    if kind == "int":
        if value < -2147483648 or value > 2147483647:
            fail("Bazel lock repository attributes require int32 values")
        return value
    if kind == "string":
        return "'" + value + "'" if value.startswith("@@") or (value.startswith("'") and value.endswith("'")) else value
    if kind in ["list", "tuple"]:
        return [_bazel_encode_repo_attribute(item) for item in value]
    if kind == "dict":
        if any([type(key) != "string" for key in value]):
            fail("Bazel lock repository attribute keys require strings or native labels")
        return {_bazel_encode_repo_attribute(key): _bazel_encode_repo_attribute(item) for key, item in value.items()}
    fail("Unsupported Bazel lock repository attribute type: " + kind)

def _bazel_decode_repo_attribute(value):
    if type(value) == "string":
        if value.startswith("@@"):
            return None
        return value[1:-1] if value.startswith("'") and value.endswith("'") else value
    if type(value) == "list":
        decoded = [_bazel_decode_repo_attribute(item) for item in value]
        return None if None in decoded else decoded
    if type(value) == "dict":
        decoded = [[_bazel_decode_repo_attribute(key), _bazel_decode_repo_attribute(item)] for key, item in value.items()]
        return None if any([None in pair for pair in decoded]) else {pair[0]: pair[1] for pair in decoded}
    return None

def _bazel_http_repo_pins(rule, repo_name, attrs):
    # Only decode string-bearing download attributes. Other fields can contain
    # native Labels, which are intentionally left to Bazel's repository rule.
    pin_attrs = ["url", "urls", "integrity", "sha256", "canonical_id", "remote_patches", "remote_file_integrity", "remote_file_urls", "remote_module_file_urls", "remote_module_file_integrity"]
    attrs = {key: _bazel_decode_repo_attribute(value) for key, value in attrs.items() if key in pin_attrs}
    if any([value == None for value in attrs.values()]):
        return []
    urls = list(attrs.get("urls") or [])
    if attrs.get("url"):
        urls.insert(0, attrs["url"])
    pins = []
    integrity = attrs.get("integrity") or ""
    sha256 = attrs.get("sha256") or ""
    if integrity and sha256:
        fail("Bazel repository " + repo_name + " cannot specify both sha256 and integrity")
    digest = _bazel_integrity_digest(integrity) if integrity else _bazel_integrity_digest({"sha256": sha256})
    if (integrity or sha256) and digest == None:
        fail("Invalid Bazel repository checksum for " + repo_name)
    explicit_id = attrs.get("canonical_id") or ""
    if urls and digest != None:
        # http.bzl uses the space-joined URLs as the default canonical id.
        pins.append(_bazel_pin("archive" if rule == "http_archive" else "file", repo_name, urls, digest, explicit_id or " ".join(urls)))
    # Patches and overlay files download with only the explicit canonical id.
    for url, integrity in sorted((attrs.get("remote_patches") or {}).items()):
        patch = _bazel_integrity_digest(integrity)
        if integrity and patch == None:
            fail("Invalid Bazel repository checksum for " + repo_name + " patch " + url)
        if patch != None:
            pins.append(_bazel_pin("patch", repo_name, [url], patch, explicit_id))
    integrities = attrs.get("remote_file_integrity") or {}
    for path, file_urls in sorted((attrs.get("remote_file_urls") or {}).items()):
        overlay = _bazel_integrity_digest(integrities.get(path) or "")
        if integrities.get(path) and overlay == None:
            fail("Invalid Bazel repository checksum for " + repo_name + " overlay " + path)
        if overlay != None and file_urls:
            pins.append(_bazel_pin("overlay", repo_name, file_urls, overlay, explicit_id))
    module_urls = attrs.get("remote_module_file_urls") or []
    module_digest = _bazel_integrity_digest(attrs.get("remote_module_file_integrity") or "")
    if attrs.get("remote_module_file_integrity") and module_digest == None:
        fail("Invalid Bazel repository checksum for " + repo_name + " MODULE.bazel")
    if module_urls and module_digest != None:
        pins.append(_bazel_pin("module", repo_name, module_urls, module_digest))
    return pins

def _bazel_lockfile_pins(lock, host_factors):
    pins = []
    for url, value in sorted((lock.get("registryFileHashes") or {}).items()):
        # Native "not found" observations do not identify content to prefetch.
        if type(value) == "string" and _bazel_is_hex(value, 64):
            pins.append(_bazel_pin("registry", url, [url], {"algorithm": "sha256", "hex": value.lower()}))
    for _, factors in sorted((lock.get("moduleExtensions") or {}).items()):
        for factor, extension in sorted(factors.items()):
            if not _bazel_factor_matches(factor, host_factors):
                continue
            for repo_name, spec in sorted((extension.get("generatedRepoSpecs") or {}).items()):
                rule = _bazel_repo_rule(spec)
                if rule != None:
                    pins.extend(_bazel_http_repo_pins(rule, repo_name, spec.get("attributes") or {}))
    return _bazel_merge_pins(pins)

def _bazel_module_source_hints(lock):
    # Registry hashes are prefetch hints, not authority for module selection.
    sources = []
    for url, value in sorted((lock.get("registryFileHashes") or {}).items()):
        if url.endswith("/source.json") and "/modules/" in url and type(value) == "string" and _bazel_is_hex(value, 64):
            registry = url[:url.rfind("/modules/")]
            registry_json = registry + "/bazel_registry.json"
            registry_hash = (lock.get("registryFileHashes") or {}).get(registry_json)
            sources.append({
                "source_json": url,
                "registry": registry,
                "registry_json": registry_json if type(registry_hash) == "string" and _bazel_is_hex(registry_hash, 64) else "",
            })
    return sources

def _bazel_construct_url(base, segments):
    url = base
    for segment in segments:
        if not url.endswith("/") and not segment.startswith("/"):
            url += "/"
        url += segment
    return url

def _bazel_registry_archive_spec(source_json_url, source_json, registry_json, bazel_version, module_url = "", module_sha256 = "", module_mirrors = []):
    parsed = json_decode(source_json, report_order = True)
    source = parsed["value"]
    if (source.get("type") or "archive") != "archive":
        _diagnostic_fail("bazel_registry_source_unsupported", "registries", "Only archive registry sources have a graph-owned repository specification", "Use an archive source or an explicit local_path_override")
    url = source.get("url") or ""
    digest = _bazel_integrity_digest(source.get("integrity") or "")
    if not url or digest == None:
        _diagnostic_fail("bazel_registry_source_invalid", "registries", "Registry archive source requires a URL and valid integrity", "Repair source.json before resolving")
    module_dir = source_json_url[:-len("/source.json")]
    version = bazel_version.split(".")
    major = int(version[0])
    minor = int(version[1])
    _, separator, rest = url.partition(":")
    rest = rest if separator else url
    without_fragment = rest.partition("#")[0]
    resource, question, query = without_fragment.partition("?")
    authority, slash, path = resource[2:].partition("/") if resource.startswith("//") else ("", "", resource)
    mirrors = (json_decode(registry_json).get("mirrors") or []) if registry_json.strip() else []
    if major > 8 or (major == 8 and minor >= 4):
        mirrors = _unique(module_mirrors + mirrors)
    urls = [_bazel_construct_url(mirror, [authority, slash + path]) + question + query for mirror in mirrors]
    urls.append(url)
    if major > 8 or (major == 8 and minor >= 3):
        urls.extend(source.get("mirror_urls") or [])
    patches = {name: source["patches"][name] for name in parsed["object_keys"].get("/patches", [])}
    overlay = {name: source["overlay"][name] for name in parsed["object_keys"].get("/overlay", [])}
    for integrity in list(patches.values()) + list(overlay.values()):
        if _bazel_integrity_digest(integrity) == None:
            _diagnostic_fail("bazel_registry_source_invalid", "registries", "Registry patch or overlay has invalid integrity", "Repair source.json before resolving")
    attrs = {
        "urls": urls, "integrity": source["integrity"], "strip_prefix": source.get("strip_prefix") or "",
        "remote_patches": {_bazel_construct_url(module_dir, ["patches", path]): integrity for path, integrity in patches.items()},
        "remote_patch_strip": source.get("patch_strip", 0),
        "remote_file_urls": {path: [_bazel_construct_url(module_dir, ["overlay", path])] for path in overlay},
        "remote_file_integrity": overlay,
    }
    if source.get("archive_type"):
        attrs["type"] = source["archive_type"]
    if module_url:
        if not _bazel_is_hex(module_sha256, 64):
            fail("Bazel registry repository requires the selected MODULE checksum")
        attrs["remote_module_file_urls"] = [module_url]
        attrs["remote_module_file_integrity"] = "sha256-" + _bazel_hex_base64(module_sha256)
    return {"repoRuleId": "@@bazel_tools//tools/build_defs/repo:http.bzl%http_archive", "attributes": _bazel_encode_repo_attribute(attrs)}

def _bazel_module_source_pins(source_json_url, source_json, registry_json, bazel_version, module_mirrors = []):
    if (json_decode(source_json).get("type") or "archive") != "archive":
        return []
    spec = _bazel_registry_archive_spec(source_json_url, source_json, registry_json, bazel_version, module_mirrors = module_mirrors)
    module_dir = source_json_url[:-len("/source.json")]
    name = module_dir[module_dir.rfind("/modules/") + len("/modules/"):].replace("/", "@")
    return _bazel_merge_pins(_bazel_http_repo_pins("http_archive", name, spec["attributes"]))

def _bazel_repository_cache_entry(pin):
    # Bazel's DownloadCache layout: content_addressable/<algorithm>/<hex>/file,
    # plus an empty id-<hash of canonical id> marker per canonical id, hashed
    # with the entry's own algorithm.
    directory = "content_addressable/" + pin["algorithm"] + "/" + pin["hex"]
    return {
        "file": directory + "/file",
        "markers": [directory + "/id-" + content_digest(cid, pin["algorithm"]) for cid in pin["canonical_ids"]],
    }

def _bazel_repository_content_impl(ctx):
    attrs = ctx["attr"]
    algorithm = attrs["algorithm"]
    digest = attrs["digest"].lower()
    if not _bazel_is_hex(digest, _BAZEL_DIGEST_HEX_LENGTHS.get(algorithm, -1)):
        fail("Invalid Bazel repository content digest for " + algorithm)
    entry = _bazel_repository_cache_entry({"algorithm": algorithm, "hex": digest, "canonical_ids": sorted(_unique(attrs.get("canonical_ids") or []))})
    root = declare_output("repository-cache")
    staging = ctx["scratch_dir"] + "/repository-cache"
    prepare_path(staging, kind = "remove")
    file = staging + "/" + entry["file"]
    download(urls = attrs["urls"], integrity = {algorithm: digest}, destination = file)
    for marker in entry["markers"]:
        write_path(staging + "/" + marker, "")
    copy_path(staging, root, kind = "tree")
    return {"label_id": ctx["label"]["id"], "artifact_root": root, "artifact_file": root + "/" + entry["file"], "algorithm": algorithm, "digest": digest}

bazel_repository_content = target_kind(
    docs = "Acquires one pinned file and its canonical-ID markers in Bazel's native repository-cache layout. This target does not select modules, evaluate repository rules or extract repositories.",
    attrs = [
        attr("urls", "list<string>", required = True, docs = "Ordered retrieval mirrors. URLs do not affect the pinned download's action identity.", configurable = False),
        attr("algorithm", "string", required = True, allowed_values = ["sha1", "sha256", "sha384", "sha512"], docs = "Native repository-cache checksum algorithm.", configurable = False),
        attr("digest", "string", required = True, docs = "Expected hexadecimal content digest.", configurable = False),
        attr("canonical_ids", "list<string>", default = "[]", docs = "Native canonical IDs authorized to reuse these bytes; each receives an empty algorithm-hashed marker.", configurable = False),
    ],
    providers = ["artifact", "bazel_repository_content"],
    verbs = [verb("build", ["default", "artifact"])],
    impl = _bazel_repository_content_impl,
    examples = [example("bazel-repository-content", name = "Pinned Bazel repository content", use_when = "You need a verified file and canonical-ID markers for a Bazel repository-cache view.")],
)

def _bazel_hex_base64(digest):
    if not _bazel_is_hex(digest, len(digest)) or len(digest) % 2:
        fail("Invalid Bazel digest hex")
    bits = 0
    width = 0
    encoded = []
    for index in range(0, len(digest), 2):
        byte = int(digest[index:index + 2], 16)
        bits = ((bits << 8) | byte) & 0xFFFF
        width += 8
        for _ in range(2):
            if width >= 6:
                width -= 6
                encoded.append(_BAZEL_BASE64[(bits >> width) & 63])
    if width:
        encoded.append(_BAZEL_BASE64[(bits << (6 - width)) & 63])
    return "".join(encoded) + "=" * ((4 - len(encoded) % 4) % 4)

def _bazel_gson_json(value):
    kind = type(value)
    if kind == "dict":
        return "{" + ",".join([_bazel_gson_json(key) + ":" + _bazel_gson_json(item) for key, item in value.items() if item != None]) + "}"
    if kind in ["list", "tuple"]:
        return "[" + ",".join([_bazel_gson_json(item) for item in value]) + "]"
    if kind == "string":
        escapes = {8: "\\b", 12: "\\f", 8232: "\\u2028", 8233: "\\u2029"}
        return '"' + "".join([escapes.get(ord(ch), _json_string(ch)[1:-1]) for ch in value.elems()]) + '"'
    return _json_encode(value)

def _bazel_ordered_attributes(value, order):
    if type(value) == "dict":
        return {key: _bazel_ordered_attributes(value[key], child) for key, child in order}
    if type(value) == "list":
        return [_bazel_ordered_attributes(value[index], order[index]) for index in range(len(value))]
    return value

def _bazel_extension_usage(module, bzl_file, symbol, usage_ids, module_key = None):
    uses = {call["attrs"]["usage"]: call["attrs"] for call in module["extensions"] if call["kind"] == "use_extension" and call["attrs"]["usage"] in usage_ids}
    if not uses or any([usage not in uses for usage in usage_ids]):
        fail("Unknown Bazel extension usage for " + bzl_file + "%" + symbol)
    record = {"extensionBzlFile": bzl_file, "extensionName": symbol}
    if any([use.get("isolate", False) for use in uses.values()]):
        if len(uses) != 1 or not module_key:
            fail("Bazel isolated extension usage requires one proxy and its owning module key")
        exported_name = uses.values()[0].get("exported_name")
        if not exported_name:
            fail("Bazel isolated extension usage must be assigned to a top-level variable")
        native_key = module_key + "_" if module_key.endswith("@") else module_key
        record["isolationKey"] = native_key + "+" + exported_name
    record["proxies"] = []
    tags = []
    for call in module["extensions"]:
        attrs = call["attrs"]
        if call["kind"] == "extension_tag" and attrs["usage"] in uses:
            tags.append({
                "tagName": attrs["tag"],
                "attributeValues": _bazel_encode_repo_attribute(_bazel_ordered_attributes(attrs["values"], attrs["attribute_order"])),
                "devDependency": uses[attrs["usage"]].get("dev_dependency", False),
                "location": {"file": "<builtin>", "line": 0, "column": 0},
            })
    record["tags"] = tags
    record["repoOverrides"] = {}
    return record

def _bazel_extension_usage_digest(extension_usages, extension_unique_name, abridged_modules, repo_overrides):
    trimmed = {
        "extensionUsages": extension_usages,
        "extensionUniqueName": extension_unique_name,
        "abridgedModules": abridged_modules,
        "repoMappings": {},
        "repoOverrides": repo_overrides,
    }
    return _bazel_hex_base64(content_digest(_bazel_gson_json(trimmed), "sha256", input_encoding = "utf16le"))

def _bazel_bzl_digest(source, loaded_digests, file_hash = "sha256", source_digest = None):
    if source_digest != None and not _bazel_is_hex(source_digest, _BAZEL_DIGEST_HEX_LENGTHS.get(file_hash, -1)):
        fail("Invalid Bazel raw source digest")
    digests = [source_digest.lower() if source_digest != None else content_digest(source, file_hash)]
    for digest in loaded_digests:
        decoded = _bazel_integrity_digest("sha256-" + digest)
        if decoded == None:
            fail("Invalid Bazel transitive load digest")
        digests.append(decoded["hex"])
    # Bzlmod loads exclude injected builtins from the native fingerprint.
    return _bazel_hex_base64(content_digest("".join(digests), "sha256", input_encoding = "hex"))

def _bazel_bzl_closure(root, sources, load_aliases = {}, source_digests = {}, file_hash = "sha256"):
    dependencies = {}
    missing = {}
    pending = [root]
    for _ in range(len(sources) + 2):
        next_pending = []
        for name in pending:
            if name in dependencies or name in missing:
                continue
            if name not in sources:
                missing[name] = True
                continue
            aliases = load_aliases.get(name, {})
            dependencies[name] = [aliases.get(literal, literal) for literal in starlark_loads(sources[name])]
            next_pending.extend(dependencies[name])
        pending = sorted(_unique(next_pending))
        if not pending:
            break
    if missing:
        return {"missing": sorted(missing.keys())}
    digests = {}
    for _ in range(len(dependencies) + 1):
        ready = [name for name in sorted(dependencies.keys()) if name not in digests and all([child in digests for child in dependencies[name]])]
        if not ready:
            break
        for name in ready:
            digests[name] = _bazel_bzl_digest(sources[name], [digests[child] for child in dependencies[name]], file_hash = file_hash, source_digest = source_digests.get(name))
    if root not in digests:
        fail("Bazel cyclic .bzl load closure: " + ", ".join(sorted([name for name in dependencies if name not in digests])))
    return {"digest": digests[root], "missing": []}

def _bazel_extension_lock_record(evaluated, bzl_digest, usage_digest, recorded_inputs):
    metadata = evaluated["metadata"]
    if metadata != None and metadata["reproducible"]:
        return None
    record = {
        "bzlTransitiveDigest": bzl_digest,
        "usagesDigest": usage_digest,
        "recordedInputs": recorded_inputs,
        "generatedRepoSpecs": evaluated["repositories"],
    }
    if metadata != None:
        regular = metadata["root_module_direct_deps"]
        dev = metadata["root_module_direct_dev_deps"]
        if regular != None or dev != None or metadata["facts"]:
            native_metadata = {"useAllRepos": "REGULAR" if regular == "all" else "DEV" if dev == "all" else "NO", "reproducible": False}
            if regular != "all" and dev != "all":
                if regular != None:
                    native_metadata["explicitRootModuleDirectDeps"] = regular
                if dev != None:
                    native_metadata["explicitRootModuleDirectDevDeps"] = dev
            record["moduleExtensionMetadata"] = native_metadata
    return record

def _bazel_lock_encode(previous, registry_hashes, yanked_versions, extensions, facts, facts_versions):
    if previous.get("lockFileVersion", 28) != 28:
        fail("Unsupported MODULE.bazel.lock format; expected lockFileVersion 28")
    for url, digest in registry_hashes.items():
        if digest != "not found" and (type(digest) != "string" or not _bazel_is_hex(digest, 64)):
            fail("Invalid Bazel registry hash for " + url)
    candidate = dict(previous)
    candidate.update({
        "lockFileVersion": 28,
        "registryFileHashes": {url: digest for url, digest in registry_hashes.items() if not url.startswith("file:")},
        "selectedYankedVersions": yanked_versions,
        "moduleExtensions": extensions,
        "facts": facts,
        "factsVersions": facts_versions,
    })
    return _json_encode(candidate) + "\n"
