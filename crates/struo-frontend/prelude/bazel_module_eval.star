_BAZEL_MODULE_PREAMBLE = '''
def _struo_capture(kind, attrs):
    record_intent({"kind": kind, "attrs": attrs})

def module(**attrs):
    _struo_capture("module", attrs)

def bazel_dep(**attrs):
    _struo_capture("bazel_dep", attrs)

def single_version_override(**attrs):
    _struo_capture("single_version_override", attrs)

def multiple_version_override(**attrs):
    _struo_capture("multiple_version_override", attrs)

def archive_override(**attrs):
    _struo_capture("archive_override", attrs)

def git_override(**attrs):
    _struo_capture("git_override", attrs)

def local_path_override(**attrs):
    _struo_capture("local_path_override", attrs)

def _struo_attribute_order(value):
    if type(value) == "dict":
        return [[key, _struo_attribute_order(item)] for key, item in value.items()]
    if type(value) in ["list", "tuple"]:
        return [_struo_attribute_order(item) for item in value]
    return []

def _struo_extension_api(allow_isolation):
    usages = []
    pending_tags = []
    exported_usages = {}

    def exported(usage):
        def capture(name):
            if usage not in exported_usages:
                exported_usages[usage] = name
        return capture

    def finish_exports():
        return exported_usages

    def tags(usage):
        def capture(name, args, attrs):
            if args:
                fail("Bazel extension tags accept only keyword arguments")
            _struo_capture("extension_tag", {"usage": usage, "tag": name, "index": len(pending_tags)})
            pending_tags.append(attrs)
        return capture

    def finish_tags():
        return [{"values": attrs, "attribute_order": _struo_attribute_order(attrs)} for attrs in pending_tags]

    def use_extension(extension_bzl_file, extension_name, dev_dependency = False, isolate = False):
        if isolate and not allow_isolation:
            fail("Bazel isolated extensions require --experimental_isolated_extension_usages")
        usage = str(len(recorded_intents()))
        _struo_capture("use_extension", {"usage": usage, "extension_bzl_file": extension_bzl_file, "extension_name": extension_name, "dev_dependency": dev_dependency, "isolate": isolate})
        proxy = invocation_proxy({}, tags(usage), on_export = exported(usage))
        usages.append((proxy, usage))
        return proxy

    def lookup(proxy):
        for candidate, usage in usages:
            if candidate == proxy:
                return usage
        fail("Expected a Bazel use_extension proxy")

    def use_repo(proxy, *args, **kwargs):
        _struo_capture("use_repo", {"usage": lookup(proxy), "imports": list(args), "renamed": kwargs})

    def override_repo(proxy, *args, **kwargs):
        _struo_capture("override_repo", {"usage": lookup(proxy), "imports": list(args), "renamed": kwargs})

    def inject_repo(proxy, *args, **kwargs):
        _struo_capture("inject_repo", {"usage": lookup(proxy), "imports": list(args), "renamed": kwargs})

    return struct(use_extension = use_extension, use_repo = use_repo, override_repo = override_repo, inject_repo = inject_repo, finish_tags = finish_tags, finish_exports = finish_exports)

_struo_api = _struo_extension_api(struo_isolated_extensions)
use_extension = _struo_api.use_extension
use_repo = _struo_api.use_repo
override_repo = _struo_api.override_repo
inject_repo = _struo_api.inject_repo

def use_repo_rule(repo_rule_bzl_file, repo_rule_name):
    def repository(**attrs):
        _struo_capture("repository_rule", {"repo_rule_bzl_file": repo_rule_bzl_file, "repo_rule_name": repo_rule_name, "values": attrs, "attribute_order": _struo_attribute_order(attrs), "dev_dependency": attrs.get("dev_dependency", False)})
    _struo_capture("use_repo_rule", {"repo_rule_bzl_file": repo_rule_bzl_file, "repo_rule_name": repo_rule_name})
    return repository

def register_toolchains(*args, **kwargs):
    _struo_capture("register_toolchains", {"patterns": list(args), "dev_dependency": kwargs.get("dev_dependency", False)})

def register_execution_platforms(*args, **kwargs):
    _struo_capture("register_execution_platforms", {"patterns": list(args), "dev_dependency": kwargs.get("dev_dependency", False)})
'''

def _bazel_evaluate_module(source, evaluator, bazel_version, is_root = False, ignore_dev = False, isolated_extensions = False):
    evaluated = evaluator(
        source + "\nstruo_final_tags = _struo_api.finish_tags()\nstruo_exported_usages = _struo_api.finish_exports()\n",
        bindings = {"struo_isolated_extensions": isolated_extensions},
        exports = ["struo_final_tags", "struo_exported_usages"],
        preamble = _BAZEL_MODULE_PREAMBLE,
        modules = {},
        recording = True,
        # A warm graph can leave large reusable arena chunks on this thread.
        # Starlark counts their capacity toward the next module's heap limit.
        limits = {"heap_bytes": 256 << 20},
    )
    calls = []
    for call in evaluated["records"]:
        if call["kind"] == "use_extension":
            attrs = dict(call["attrs"], exported_name = evaluated["exports"]["struo_exported_usages"].get(call["attrs"]["usage"], ""))
            call = dict(call, attrs = attrs)
        elif call["kind"] == "extension_tag":
            attrs = dict(call["attrs"])
            index = attrs.pop("index")
            attrs.update(evaluated["exports"]["struo_final_tags"][index])
            call = dict(call, attrs = attrs)
        calls.append(call)
    return _bazel_module_from_calls(calls, is_root = is_root, ignore_dev = ignore_dev, bazel_version = bazel_version)
