# Secret provider modules. A root `[secret_providers.<name>]` entry names one
# of these kinds and its settings; `secret_from_provider(name, reference)`
# resolves by calling the kind's function with `(settings, reference)`. Each
# function returns a generic source, so Struo's own rules for that source
# apply: a command's program is never one from the workspace.

def _settings(kind, settings, allowed):
    unknown = sorted([key for key in settings if key not in allowed])
    if unknown:
        fail("{} provider settings {} are unknown; use: {}".format(kind, unknown, ", ".join(allowed)))
    return settings

def _command(argv, settings, json_path = None, version_json_path = None):
    fields = {}
    if json_path:
        fields["json_path"] = json_path
    if version_json_path:
        fields["version_json_path"] = version_json_path
    return secret_from_command(argv, timeout_seconds = settings.get("timeout_seconds", 30), **fields)

def _onepassword(settings, reference):
    settings = _settings("onepassword", settings, ["account", "vault", "timeout_seconds"])
    if not reference.startswith("op://"):
        vault = settings.get("vault")
        if not vault:
            fail("onepassword references are `op://vault/item/field`, or `item/field` when the provider sets `vault`, got `{}`".format(reference))
        reference = "op://{}/{}".format(vault, reference)
    argv = ["op", "read"]
    if settings.get("account"):
        argv += ["--account", settings["account"]]
    return _command(argv + [reference], settings)

def _vault(settings, reference):
    settings = _settings("vault", settings, ["address", "namespace", "mount", "kv_version", "timeout_seconds"])
    kv_version = settings.get("kv_version", 2)
    if kv_version not in (1, 2):
        fail("vault provider kv_version is 1 or 2, got `{}`".format(kv_version))
    path, separator, field = reference.partition("#")
    if not separator or not path or not field or "." in field:
        fail("vault references are `path#field`, such as `ci/forge#token`, with no `.` in the field, got `{}`".format(reference))
    argv = ["vault", "kv", "get", "-format=json", "-mount=" + settings.get("mount", "secret")]
    if settings.get("address"):
        argv.append("-address=" + settings["address"])
    if settings.get("namespace"):
        argv.append("-namespace=" + settings["namespace"])
    # Version 2 of the KV engine nests the secret under `data.data` and
    # numbers each write; version 1 keeps it under `data`, unversioned.
    if kv_version == 1:
        return _command(argv + [path], settings, "data." + field)
    return _command(argv + [path], settings, "data.data." + field, "data.metadata.version")

def _aws_secrets_manager(settings, reference):
    settings = _settings("aws_secrets_manager", settings, ["region", "profile", "timeout_seconds"])
    argv = ["aws", "secretsmanager", "get-secret-value", "--secret-id", reference, "--output", "json"]
    if settings.get("region"):
        argv += ["--region", settings["region"]]
    if settings.get("profile"):
        argv += ["--profile", settings["profile"]]
    return _command(argv, settings, "SecretString", "VersionId")

def _gcp_secret_manager(settings, reference):
    settings = _settings("gcp_secret_manager", settings, ["project", "timeout_seconds"])
    name, separator, version = reference.partition("@")
    if not name or (separator and not version):
        fail("gcp_secret_manager references are `name` or `name@version`, got `{}`".format(reference))
    argv = ["gcloud", "secrets", "versions", "access", version or "latest", "--secret=" + name]
    if settings.get("project"):
        argv.append("--project=" + settings["project"])
    return _command(argv, settings)

SECRET_PROVIDERS = {
    "aws_secrets_manager": _aws_secrets_manager,
    "gcp_secret_manager": _gcp_secret_manager,
    "onepassword": _onepassword,
    "vault": _vault,
}
