def _gradle_capture_workspace(ctx):
    package = ctx["label"]["package"]
    prefix = package + "/" if package else ""
    excluded = [pattern for name in [".git", ".gradle"] for pattern in [name + "/**", "**/" + name + "/**"]]
    paths = [path[len(prefix):] for path in glob(["**/*.java", "**/*.kt", "src/**", "buildSrc/**", "build-logic/**"], exclude = excluded)]
    texts = [path for path in ctx["files"] if path not in paths]
    return _gradle_capture_inputs(texts, paths, package)

def _gradle_capture_inputs(text_paths, inventory_paths, package = ""):
    paths = sorted({path: True for path in text_paths + inventory_paths})
    if len(paths) > 65536:
        _gradle_dsl_fail("resolver_inputs", "File inventory exceeds the bounded configuration input count")
    root = workspace_root() + ("/" + package if package else "")
    texts = {}
    inventory = []
    for path in paths:
        if not path or "\\" in path or any([part in ["", ".", ".."] for part in path.split("/")]):
            _gradle_dsl_fail(path, "Capture paths must be package-relative file paths")
        absolute = root + "/" + path
        if not host_file_exists(absolute):
            _gradle_dsl_fail(path, "Selected configuration input is missing or is not a regular file")
        if not host_path_is_within(absolute, root):
            _gradle_dsl_fail(path, "Selected input resolves outside its owning package")
        inventory.append({"path": path, "sha256": host_file_sha256(absolute), "size": host_file_size(absolute), "symlink": host_symlink_target(absolute)})
        if path in text_paths:
            decoded = host_file_read(absolute, capture_errors = True)
            if decoded["error"] != None:
                _gradle_dsl_fail(path, "Evaluated configuration input must be bounded UTF-8 text")
            texts[path] = decoded["value"]
    return {"version": 1, "files": texts, "inventory": inventory}
