"""Writes MIGRATION.md: what moved, and every behavior that did not."""

SECTIONS = (
    ("unsupported", "Not migrated", "Struo does not do these yet. The Bazel source is kept as a comment in the matching struo.star."),
    ("changed", "Behaves differently", "These targets migrated, but Struo builds or runs them differently from Bazel."),
    ("dropped", "Dropped", "These Bazel settings have no Struo equivalent and no effect on the build outputs."),
)


def render_report(migration):
    lines = ["# Bazel to Struo migration", ""]
    targets = [(p, name, t) for p in migration.packages for name, t in p.targets]
    lines += [f"Migrated {len(targets)} targets in {len(migration.packages)} packages. The Bazel files are unchanged.", ""]
    lines += ["| Target | Struo kind | From |", "| --- | --- | --- |"]
    for package, name, target in targets:
        target_id = f"{package.path}/{name}" if package.path else name
        lines.append(f"| `{target_id}` | `{target.kind}` | `{package.build_file}` |")
    for severity, title, intro in SECTIONS:
        findings = [f for f in migration.findings if f.severity == severity]
        lines += ["", f"## {title} ({len(findings)})", ""]
        if not findings:
            lines.append("None.")
            continue
        lines += [intro, ""]
        for f in findings:
            subject = f"`{f.target}` " if f.target else ""
            lines.append(f"- `{f.location}` {subject}{f.message}")
    lines += [
        "",
        "## Further reading",
        "",
        "- [Starlark Build Files](https://struo.run/docs/guide/graph/starlark) describes the `struo.star` format these files use.",
        "- [Bazel Parity](https://struo.run/docs/guide/graph/bazel-parity) compares Struo with Bazel and lists the known gaps.",
        "",
        "Edit these files directly or with `struo edit apply`, then run `struo query validate-workspace`.",
    ]
    return "\n".join(lines) + "\n"
