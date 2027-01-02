use super::{all_prelude_source, eval_prelude_source_to_repr};

fn lock_fixture(setup: &str) -> Result<serde_json::Value, String> {
    let fixture = r#"
def wheel(tag, digest):
    return {"filename": "lib-1-" + tag + ".whl", "yanked": False, "digests": {"sha256": digest * 64}}
args = {"owner": "packages", "manifest": "lib", "requests": ["lib"], "previous": {},
        "updates": {}, "releases": {}, "choices": [], "metadata": {"lib/1": []}, "round": 0, "refresh": "test"}
body = {"info": {"version": "2", "requires_dist": []}, "releases": {"1": [wheel("py3-none-any", "a")], "2": [wheel("py3-none-any", "b")]}}
headers = "Provides-Extra: Fast_IO\r\n\r\nProvides-Extra: missing"
requirements = ["lib"]
"#;
    let resolve = r#"
environment = _pyproject_environment(args.get("spec", ""))
args["python"] = environment
roots = [_pypi_requirement(text, environment = environment) for text in requirements]
args["roots"] = [root for root in roots if root != None]
inputs = {"p_0": [{"files": {"body": _json_encode(body)}}]}
def resolve(args, inputs):
    proposal = python_registry_metadata({"args": args, "after": inputs.keys(), "inputs": inputs})
    if "deferred" in proposal:
        if proposal["targets"][0]["attrs"]["url"] != "https://files.pythonhosted.org/packages/lib.whl.metadata":
            fail("Unexpected metadata URL")
        inputs = {"p_0": [{"files": {"body": headers}}]}
        proposal = python_registry_metadata({"args": proposal["deferred"][0]["args"], "after": inputs.keys(), "inputs": inputs})
    return proposal
proposal = resolve(args, inputs)
result = _json_encode(toml_decode(proposal["targets"][0]["attrs"]["files"]["lib.toml"]))
"#;
    let source = format!("{}\n{fixture}\n{setup}\n{resolve}", all_prelude_source());
    Ok(serde_json::from_str(&eval_prelude_source_to_repr(source)?).unwrap())
}

#[test]
fn python_lock_prunes_impossible_platform_intersections() {
    let setup = r#"requirements = ["lib==1; sys_platform == 'win32'", "lib==2; platform_system == 'Linux'"]"#;
    let pins = lock_fixture(setup).unwrap();
    assert!(pins["1"]["marker"].is_string());
    assert!(pins["2"]["marker"].is_string());
    assert!(lock_fixture(&setup.replace("Linux", "Windows"))
        .unwrap_err()
        .contains("No compatible wheel"));
    let membership =
        r#"requirements = ["lib==1; sys_platform in 'aix'", "lib==2; sys_platform in 'freebsd'"]"#;
    assert!(lock_fixture(membership).is_ok());
    for setup in [
        r#"requirements = ["lib==1; os_name == 'nt'", "lib==2; sys_platform == 'linux'"]"#,
        r#"requirements = ["lib==1; sys_platform in 'linux,darwin'", "lib==2; sys_platform not in 'linux,darwin,win32'"]"#,
        r#"requirements = ["lib==1; implementation_version >= '3.12' and implementation_version < '3.13'", "lib==2; implementation_version != '3.12.*'"]"#,
    ] {
        let pins = lock_fixture(setup).unwrap();
        assert_eq!(pins.as_object().unwrap().len(), 2);
    }
    let overlap = r#"requirements = ["lib==1; implementation_version < '3.11'", "lib==2; python_version >= '3.12'"]"#;
    assert!(lock_fixture(overlap)
        .unwrap_err()
        .contains("No compatible wheel"));
}

#[test]
fn python_lock_checks_conditional_wheels_and_prunes_inactive_transitive_edges() {
    let setup = r#"
requirements = ["lib==2; python_version >= '3.12'"]
body["info"]["requires_dist"] = ["exceptiongroup>=1.0.0rc8; python_version < '3.12'"]
body["releases"]["2"] = [wheel("cp311-cp311-win_amd64", "b")]
"#;
    assert!(lock_fixture(setup)
        .unwrap_err()
        .contains("No compatible wheel for lib"));
    let pins = lock_fixture(&setup.replace("cp311-cp311", "cp312-cp312")).unwrap();
    assert_eq!(pins["2"]["marker"], "python_version >= '3.12'");
    for condition in [
        "python_version in '3.12, 3.13'",
        "python_full_version == '3.12.*'",
        "python_version not in '3.11, 3.13'",
    ] {
        let conditional = setup.replace("python_version >= '3.12'", condition);
        let error = lock_fixture(&conditional).unwrap_err();
        assert!(error.contains("No compatible wheel for lib"), "{error}");
        assert!(
            lock_fixture(&conditional.replace("cp311-cp311", "cp312-abi3"))
                .unwrap()
                .get("2")
                .is_some()
        );
    }
    let setup =
        r#"body["info"]["requires_dist"] = ["exceptiongroup>=1.0.0rc8; python_version < '3.11'"]"#;
    assert!(lock_fixture(setup).unwrap().get("2").is_some());
}

#[test]
fn python_lock_reconsiders_releases_without_the_requested_extra() {
    let setup = r#"
requirements = ["lib[secure]>=1.dev0"]
body["info"]["provides_extra"] = []
args["extras"] = {"lib/1": ["secure"]}
"#;
    assert!(lock_fixture(setup).unwrap().get("1").is_some());
    assert!(lock_fixture(&setup.replace(">=1.dev0", ">=2"))
        .unwrap_err()
        .contains("does not provide the extra 'secure'"));
}

#[test]
fn python_lock_imports_only_compatible_registry_versions_and_recomputes_hashes() {
    let setup = r#"
args["imported"] = _pyproject_preferences('''
[[package]]
name = "lib"
version = "1"
source = { registry = "https://pypi.org/simple" }
''')
"#;
    let pins = lock_fixture(setup).unwrap();
    assert_eq!(pins["1"]["hashes"][0], "a".repeat(64));
    for suffix in [
        "requirements = ['lib>=2']",
        "args['updates']['lib'] = ''",
        "args['previous']['lib'] = {'2': {'hashes': ['b' * 64]}}",
    ] {
        assert!(lock_fixture(&format!("{setup}\n{suffix}"))
            .unwrap()
            .get("2")
            .is_some());
    }
    assert!(lock_fixture(&setup.replace("pypi.org", "example.com"))
        .unwrap()
        .get("2")
        .is_some());
}

#[test]
fn python_lock_checks_interpreter_tags_before_selecting_native_releases() {
    let setup = r#"
args["spec"] = "==3.12.*"
body["releases"]["2"] = [wheel("cp311-cp311-win_amd64", "b")]
"#;
    assert!(lock_fixture(setup).unwrap().get("1").is_some());
    assert!(lock_fixture(&setup.replace("cp311-cp311", "cp311-abi3"))
        .unwrap()
        .get("2")
        .is_some());
}

#[test]
fn python_lock_compares_minor_and_full_versions_at_patch_boundaries() {
    let setup = r#"requirements = ["lib==1; python_version < '3.12'", "lib==2; python_full_version >= '3.12.0'"]"#;
    assert_eq!(lock_fixture(setup).unwrap().as_object().unwrap().len(), 2);
    assert!(lock_fixture(&setup.replace("3.12.0", "3.11.9"))
        .unwrap_err()
        .contains("No compatible wheel"));
}

#[test]
fn python_lock_ignores_unsupported_direct_requirements() {
    let setup =
        r#"requirements = ["lib==0; python_version < '3.11'", "lib==2; python_version >= '3.11'"]"#;
    assert_eq!(
        lock_fixture(setup).unwrap()["2"]["marker"],
        serde_json::Value::Null
    );
    assert!(lock_fixture(r#"args["spec"] = "<3.11""#)
        .unwrap_err()
        .contains("3.11"));
}

#[test]
fn python_lock_preserves_each_compatible_pin_until_updated() {
    let setup = r#"
requirements = ["lib>=1; python_version < '3.12'", "lib==2; python_version >= '3.12'"]
args["previous"] = {"lib": {"1": {"hashes": ["a" * 64], "marker": "python_version < '3.12'"},
                            "2": {"hashes": ["b" * 64], "marker": "python_version >= '3.12'"}}}
"#;
    let pins = lock_fixture(setup).unwrap();
    assert_eq!(pins["1"]["marker"], "python_version < '3.12'");
    assert_eq!(pins["2"]["marker"], "python_version >= '3.12'");
    let updated = lock_fixture(&format!("{setup}\nargs['updates']['lib'] = ''")).unwrap();
    assert!(updated.get("1").is_none());
    let downgraded = lock_fixture(
        r#"
args["previous"] = {"lib": {"2": {"hashes": ["b" * 64]}}}
args["updates"]["lib"] = "1"
"#,
    )
    .unwrap();
    assert_eq!(downgraded["1"]["hashes"][0], "a".repeat(64));
    assert!(downgraded.get("2").is_none());
}

#[test]
fn python_lock_recovers_missing_dependencies_from_wheel_headers() {
    let setup = r#"
body["info"].update({"requires_dist": None, "provides_extra": []})
body["urls"] = [dict(body["releases"]["2"][0], url = "https://files.pythonhosted.org/packages/lib.whl")]
args["releases"]["helper"] = {"1": {"": ["c" * 64]}}
args["metadata"]["helper/1"] = []
headers = "Requires-Dist: helper\r\n (>=2)\r\n\r\nRequires-Dist: nonexistent"
"#;
    assert!(lock_fixture(setup).unwrap().get("1").is_some());
    assert!(lock_fixture(&setup.replace(">=2", ">=1"))
        .unwrap()
        .get("2")
        .is_some());
}

#[test]
fn python_lock_checks_wheel_extra_headers_when_json_omits_them() {
    let setup = r#"
requirements = ["lib[missing]==2"]
body["releases"]["2"][0]["url"] = "https://files.pythonhosted.org/packages/lib.whl"
body["urls"] = body["releases"]["2"]
"#;
    let error = lock_fixture(setup).unwrap_err();
    assert!(
        error.contains("does not provide the extra 'missing'"),
        "{error}"
    );
    assert!(lock_fixture(&setup.replace("missing", "fast-io"))
        .unwrap()
        .get("2")
        .is_some());
}

#[test]
fn pyproject_combines_static_dependencies_test_extras_and_included_groups() {
    let fixture = r#"
document = toml_decode('''
[project]
name = "my-project"
dependencies = ["click"]
[project.optional-dependencies]
test = ["My_Project[helpers]; sys_platform == 'linux'"]
helpers = ["my-project[runner]"]
runner = ["httpx; python_version >= '3.12'"]
testing = ["coverage"]
docs = ["sphinx"]
[tool.hatch.envs.test]
dependencies = ["freezegun"]
[build-system]
build-backend = "flit_core.buildapi"
requires = ["flit_core"]
[dependency-groups]
dev = [{include-group = "test"}, {include-group = "shared"}]
test = ["pytest", {include-group = "shared"}]
shared = ["requests[socks]"]
unused = ["unused"]
''')
environment = _pyproject_environment(document["project"].get("requires-python", ""))
result = _json_encode(_pyproject_requirements(document, environment, "  # comment\ntrio  # test\npytest\n"))
"#;
    let evaluate =
        |input: &str| eval_prelude_source_to_repr(format!("{}\n{input}", all_prelude_source()));
    assert_eq!(
        serde_json::from_str::<Vec<String>>(&evaluate(fixture).unwrap()).unwrap(),
        [
            "click",
            "coverage",
            "flit_core",
            "freezegun",
            "httpx; (sys_platform == 'linux') and (python_version >= '3.12')",
            "pytest",
            "requests[socks]",
            "trio"
        ]
    );
    for group in ["dev", "missing"] {
        let invalid = fixture.replace(
            "\"requests[socks]\"",
            &format!("{{include-group = \"{group}\"}}"),
        );
        let error = evaluate(&invalid).unwrap_err();
        assert!(error.contains("Cyclic or missing include-group"), "{error}");
    }
    let prerelease = fixture
        .replace("[project]", "[project]\nversion = '1.0rc1'")
        .replace("My_Project[helpers]", "My_Project[helpers]>=0.9");
    let error = evaluate(&prerelease).unwrap_err();
    assert!(error.contains("numeric project version"), "{error}");
    let duplicate = fixture.replace("docs =", "HELPERS = []\ndocs =");
    let error = evaluate(&duplicate).unwrap_err();
    assert!(error.contains("Duplicate normalized extra"), "{error}");
    let conditional = fixture
        .replace(
            "[project]",
            "[project]\nversion = '1.0'\nrequires-python = '>=3.12'",
        )
        .replace(
            "My_Project[helpers]; sys_platform == 'linux'",
            "My_Project[helpers]>=2; python_version < '3.12'",
        );
    assert!(!evaluate(&conditional).unwrap().contains("httpx"));
    let excluded = conditional.replace("'>=3.12'", "'>=3.11,!=3.11.*'");
    assert!(!evaluate(&excluded).unwrap().contains("httpx"));
    let upper = conditional
        .replace("'>=3.12'", "'<3.13,!=3.12.*'")
        .replace("< '3.12'", ">= '3.12'");
    assert!(!evaluate(&upper).unwrap().contains("httpx"));
    let nested = fixture
        .replace("[project]", "[project]\nversion = '1.0'")
        .replace("sys_platform == 'linux'", "python_version < '3.12'")
        .replace(
            "my-project[runner]",
            "my-project[runner]==2; python_version >= '3.12'",
        );
    assert!(!evaluate(&nested).unwrap().contains("httpx"));
    assert!(evaluate(&nested.replace("< '3.12'", "<= '3.12'"))
        .unwrap_err()
        .contains("Local version does not satisfy"));
    let error = evaluate(&conditional.replace("< '3.12'", "<= '3.12'")).unwrap_err();
    assert!(error.contains("Local version does not satisfy"), "{error}");
}

#[test]
fn python_markers_compare_release_components_like_uv() {
    let fixture = r#"
facts = [["python_full_version", "==", "'3.12.3'"]]
result = _json_encode([_pypi_marker("python_full_version " + condition, None, facts) for condition in [
    "< '3.13.0rc1'", "< '3.12.3rc1'", "== '3.12.3.0'", "== '3.12.3.1'", "< '3.12.3.1'",
]])
"#;
    let result =
        eval_prelude_source_to_repr(format!("{}\n{fixture}", all_prelude_source())).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result).unwrap(),
        serde_json::json!(["", null, "", null, ""])
    );
}

#[test]
fn python_lock_rejects_markers_that_uv_cannot_install() {
    let error = lock_fixture(r#"requirements = ["lib; python_version === '3.12'"]"#).unwrap_err();
    assert!(
        error.contains("Invalid or unsupported Python marker"),
        "{error}"
    );
}

#[test]
fn python_lock_splits_transitive_versions_and_keeps_shared_pins_unconditional() {
    let fixture = r#"
def project(name, versions, deps):
    files = {v: [{"filename": name + "-" + v + "-py3-none-any.whl", "yanked": False,
                  "requires_python": ">=3.12" if v == "2" else ">=3.9",
                  "digests": {"sha256": v * 64}}] for v in versions}
    body = {"info": {"version": versions[0], "requires_dist": deps}, "releases": files}
    return [{"files": {"body": _json_encode(body)}}]

args = {"owner": "packages", "manifest": "app", "requests": ["app", "lib", "common", "old"],
        "roots": [_pypi_requirement("app")], "previous": {}, "updates": {},
        "releases": {}, "choices": [], "metadata": {"lib/1": ["common", "old"]}}
inputs = {
    "p_0": project("app", ["1"], ["lib<2; python_version < '3.12'", "lib>=2; python_version > '3.11'"]),
    "p_1": project("lib", ["2", "1"], ["common"]),
    "p_2": project("common", ["1"], []),
    "p_3": project("old", ["1"], []),
}
proposal = python_registry_metadata({"args": args, "after": inputs.keys(), "inputs": inputs})
files = proposal["targets"][0]["attrs"]["files"]
result = _json_encode({name: toml_decode(body) for name, body in files.items() if name != "_project.toml"})
"#;
    let source = format!("{}\n{fixture}", all_prelude_source());
    let pins: serde_json::Value =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    assert_eq!(pins["lib.toml"]["1"]["marker"], "python_version < '3.12'");
    assert_eq!(pins["lib.toml"]["2"]["marker"], "python_version >= '3.12'");
    assert_eq!(pins["lib.toml"]["2"]["hashes"][0], "2".repeat(64));
    assert_eq!(pins["old.toml"]["1"]["marker"], "python_version < '3.12'");
    assert!(!pins["common.toml"]["1"]
        .as_object()
        .unwrap()
        .contains_key("marker"));
    let restricted = fixture.replace(
        "args = {",
        "args = {\"python\": _pyproject_environment('>=3.12'), ",
    );
    let source = format!("{}\n{restricted}", all_prelude_source());
    let pins: serde_json::Value =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    assert_eq!(
        pins["lib.toml"],
        serde_json::json!({"2": {"hashes": ["2".repeat(64)]}})
    );
    assert!(pins.get("old.toml").is_none());
    let overlap = fixture.replace("python_version < '3.12'", "python_version < '3.13'");
    let error =
        eval_prelude_source_to_repr(format!("{}\n{overlap}", all_prelude_source())).unwrap_err();
    assert!(error.contains("No compatible wheel for lib"), "{error}");
}

#[test]
fn python_lock_scopes_nested_extras_to_the_paths_that_request_them() {
    let fixture = r#"
def project(name, deps, extras):
    wheel = {"filename": name + "-1-py3-none-any.whl", "yanked": False, "digests": {"sha256": "a" * 64}}
    body = {"info": {"version": "1", "requires_dist": deps, "provides_extra": extras}, "releases": {"1": [wheel]}}
    return [{"files": {"body": _json_encode(body)}}]

roots = ["app", "app[Fast_IO,cli]; python_version<'3.12'", "client", "util; sys_platform == 'win32'"]
args = {"owner": "packages", "manifest": "\n".join(roots), "requests": ["app", "client", "driver", "util"],
        "roots": [_pypi_requirement(item) for item in roots], "previous": {}, "updates": {},
        "releases": {}, "choices": [], "metadata": {}}
inputs = {
    "p_0": project("app", ["client[tls]; extra == 'fast.io' and (sys_platform=='linux' or sys_platform=='darwin')",
                           "util; 'cli' == extra", "unused; extra == 'debug'"], ["fast-io", "cli", "debug"]),
    "p_1": project("client", ["driver; (extra == 'tls' or extra == 'secure') and platform_machine not in 'i386,i686'"], ["tls", "secure"]),
    "p_2": project("driver", [], []),
    "p_3": project("util", [], []),
}
proposal = python_registry_metadata({"args": args, "after": inputs.keys(), "inputs": inputs})
files = proposal["targets"][0]["attrs"]["files"]
result = _json_encode({name: toml_decode(body)["1"].get("marker") for name, body in files.items() if name != "_project.toml"})
"#;
    let source = format!("{}\n{fixture}", all_prelude_source());
    let markers: serde_json::Value =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    assert_eq!(
        markers,
        serde_json::json!({
            "app.toml": null,
            "client.toml": null,
            "driver.toml": "(sys_platform == 'linux' or sys_platform == 'darwin') and platform_machine not in 'i386,i686' and python_version < '3.12'",
            "util.toml": "python_version < '3.12' or sys_platform == 'win32'",
        })
    );
}

#[test]
fn python_lock_pins_native_wheels_across_platforms_and_stable_abis() {
    let fixture = r#"
def wheel(tag, digest, yanked = False):
    return {"filename": "native-1-" + tag + ".whl", "yanked": yanked,
            "requires_python": ">=3.8", "digests": {"sha256": digest * 64}}
files = [
    wheel("cp312-cp312-manylinux_2_17_x86_64", "c"),
    wheel("cp38-abi3-macosx_11_0_arm64", "a"),
    wheel("cp311-cp311-win_amd64", "b"),
    wheel("cp310-cp310-win_amd64", "d"),
    wheel("cp312-cp312-musllinux_1_2_x86_64", "e", yanked = True),
    {"filename": "native-1.tar.gz", "yanked": False},
]
args = {"owner": "packages", "manifest": "native\n", "requests": ["native"],
        "roots": [_pypi_requirement("native")], "previous": {}, "updates": {},
        "releases": {}, "choices": [], "metadata": {}}
body = {"info": {"version": "1", "requires_dist": []}, "releases": {"1": files, "2": files[3:]}}
inputs = {"p_0": [{"files": {"body": _json_encode(body)}}]}
proposal = python_registry_metadata({"args": args, "after": inputs.keys(), "inputs": inputs})
result = _json_encode(toml_decode(proposal["targets"][0]["attrs"]["files"]["native.toml"])["1"]["hashes"])
"#;
    let source = format!("{}\n{fixture}", all_prelude_source());
    let hashes: Vec<String> =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    assert_eq!(hashes, ["a".repeat(64), "b".repeat(64), "c".repeat(64)]);
}

#[test]
fn python_lock_reconsiders_the_package_that_requested_a_transitive_extra() {
    let pins = lock_fixture(
        r#"
requirements = ["client", "lib", "transport==1"]
args["releases"] = {"client": {"1": {"": ["a" * 64]}}, "transport": {"1": {"": ["b" * 64]}}}
args["metadata"]["client/1"] = ["transport>=2; extra == 'fast'"]
args["extras"] = {"client/1": ["fast"]}
args["metadata"]["transport/1"] = []
body["info"]["requires_dist"] = ["client[fast]"]
args["metadata"]["lib/1"] = ["client"]
"#,
    )
    .unwrap();
    assert!(pins.get("1").is_some());
    assert!(pins.get("2").is_none());
}

#[test]
fn python_lock_reconsiders_versions_when_transitive_constraints_conflict() {
    let fixture = r#"
def project(name, versions, deps):
    wheel = {"filename": name + "-1-py3-none-any.whl", "yanked": False,
             "requires_python": ">=3.9,!=3.10.*", "digests": {"sha256": "a" * 64}}
    body = {"info": {"version": versions[0], "requires_dist": deps},
            "releases": {v: [wheel] for v in versions}}
    return [{"files": {"body": _json_encode(body)}}]

args = {"owner": "packages", "manifest": "A_Pkg\nb==1\nother\n", "requests": ["a-pkg", "b", "other"],
        "roots": [_pypi_requirement("A_Pkg"), _pypi_requirement("b==1"), _pypi_requirement("other")],
        "previous": {}, "updates": {}, "releases": {}, "choices": [],
        "metadata": {"a-pkg/1.9": ["b>=1", "optional; extra == 'dev'"]}}
inputs = {"p_0": project("a_pkg", ["1.10", "1.9"], ["b>=2"]),
          "p_1": project("b", ["1.0"], []),
          "p_2": project("other", ["2", "1"], [])}
proposal = python_registry_metadata({"args": args, "after": inputs.keys(), "inputs": inputs})
result = _json_encode(proposal["targets"][0]["attrs"]["files"])
"#;
    let source = format!("{}\n{fixture}", all_prelude_source());
    let files: serde_json::Value =
        serde_json::from_str(&eval_prelude_source_to_repr(source).unwrap()).unwrap();
    assert!(files["other.toml"].as_str().unwrap().contains("[\"2\"]"));
    assert!(files["a-pkg.toml"].as_str().unwrap().contains("[\"1.9\"]"));
    assert!(files["b.toml"].as_str().unwrap().contains("[\"1.0\"]"));
}
