use super::*;
use serde_json::json;

struct ContextFixture {
    root: TempDir,
    manifests: serde_json::Value,
    members: Vec<String>,
}

impl ContextFixture {
    fn new(resolver: &str, members: &[&str], manifests: &[(&str, &str)]) -> Self {
        let root = TempDir::new().unwrap();
        let members = members
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        let excluded = manifests
            .iter()
            .map(|(name, _)| (*name).to_owned())
            .filter(|name| !members.contains(name))
            .collect::<Vec<_>>();
        std::fs::write(
            root.path().join("Cargo.toml"),
            format!(
                "[workspace]\nresolver = {resolver:?}\nmembers = {}\nexclude = {}\n",
                json!(members),
                json!(excluded),
            ),
        )
        .unwrap();
        let mut documents = serde_json::Map::new();
        for (name, body) in manifests {
            let directory = root.path().join(name);
            std::fs::create_dir_all(directory.join("src")).unwrap();
            std::fs::write(directory.join("src/lib.rs"), "").unwrap();
            std::fs::write(directory.join("build.rs"), "fn main() {}\n").unwrap();
            let manifest =
                format!("[package]\nname = {name:?}\nversion = '1.0.0'\nedition = '2021'\n{body}");
            std::fs::write(directory.join("Cargo.toml"), &manifest).unwrap();
            documents.insert((*name).to_owned(), json!(manifest));
        }
        Self {
            root,
            manifests: json!(documents),
            members,
        }
    }

    fn native(&self, args: &[&str]) -> std::process::Output {
        let output = Command::new("cargo")
            .args(args)
            .arg("--offline")
            .current_dir(self.root.path())
            .env("CARGO_HOME", self.root.path().join("home"))
            .env("CARGO_TARGET_DIR", self.root.path().join("target"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn resolve(&self, resolver: &str, roots: &[&str], dev: bool) -> serde_json::Value {
        serde_json::from_str(&eval_prelude_source_to_repr(format!(r#"
{prelude}
documents = json_decode({documents:?})
members = json_decode({members:?})
packages = [dict(_cargo_manifest_package(toml_decode(documents[name]), name), source = "path+" + name, workspace_member = name in members, proc_macro = toml_decode(documents[name]).get("lib", {{}}).get("proc-macro", False)) for name in sorted(documents)]
packages = [dict(package, dependencies = [dict(dep, source = "path+" + dep["name"]) for dep in package["dependencies"]]) for package in packages]
before = repr(packages)
answer = _cargo_resolve_manifest_graph(packages, [{{"name": name, "source": "path+" + name}} for name in json_decode({roots:?})], resolver = {resolver:?}, host = {{"triple": "x86_64-unknown-linux-gnu", "cfg": {{"unix": [], "target_os": ["linux"]}}}}, target = {{"triple": "x86_64-unknown-linux-gnu", "cfg": {{"unix": [], "target_os": ["linux"]}}}}, dev_units = {dev})
result = _json_encode(dict(answer, unchanged = before == repr(packages)))
"#, prelude = all_prelude_source(), documents = self.manifests.to_string(), members = json!(self.members).to_string(), roots = json!(roots).to_string(), dev = if dev { "True" } else { "False" })).unwrap()).unwrap()
    }
}

#[test]
fn cargo_contexts_are_order_independent_and_bound_platform_work() {
    let answer: serde_json::Value = serde_json::from_str(&eval_prelude_source_to_repr(format!(r#"
{prelude}
left = {{"name": "left", "version": "1.0.0", "source": "path+left", "workspace_member": True, "dependencies": [{{"name": "common", "source": "path+common", "features": ["left"]}}]}}
right = {{"name": "right", "version": "1.0.0", "source": "path+right", "workspace_member": True, "dependencies": [{{"name": "common", "source": "path+common", "features": ["right"]}}]}}
common = {{"name": "common", "version": "1.0.0", "source": "path+common", "features": {{"left": [], "right": []}}}}
packages = [left, right, common]
roots = [{{"name": p["name"], "source": p["source"]}} for p in [left, right]]
first = _cargo_resolve_manifest_graph(packages, roots)
second = _cargo_resolve_manifest_graph(list(reversed(packages)), list(reversed(roots)))
large = dict(left, dependencies = [dict(left["dependencies"][0], target = "cfg(all(" + ",".join(["unix"] * 1000) + "))")])
limited = _cargo_resolve_manifest_graph([large, common], roots[:1], max_work = 2000)
result = _json_encode({{"status": first["status"], "features": [unit["features"] for unit in first.get("units", []) if unit["package"][0] == "common"], "same_units": first.get("units") == second.get("units"), "same_selection": first.get("selection", {{}}).get("packages") == second.get("selection", {{}}).get("packages"), "limit": limited["status"], "code": limited["diagnostic"]["code"]}})
"#, prelude = all_prelude_source())).unwrap()).unwrap();
    assert_eq!(answer["status"], "resolved");
    assert_eq!(answer["features"], json!([["left", "right"]]));
    assert_eq!(answer["same_units"], true);
    assert_eq!(answer["same_selection"], true);
    assert_eq!(answer["limit"], "limit");
    assert_eq!(answer["code"], "cargo.resolve.limit");
}

#[test]
fn cargo_contexts_resolve_a_wide_locked_workspace_within_budget() {
    let answer = eval_prelude_source_to_repr(format!(
        "{}\n{}",
        all_prelude_source(),
        r#"
libs = [{"name": "lib" + str(i), "version": "1.0.0", "source": "path+lib" + str(i), "workspace_member": True} for i in range(128)]
app = {"name": "app", "version": "1.0.0", "source": "path+app", "workspace_member": True, "dependencies": [{"name": p["name"], "source": p["source"]} for p in libs]}
packages = libs + [app]
locked = [dict(p, dependencies = [_cargo_solver_identity(lib) for lib in libs] if p == app else []) for p in packages]
answer = _cargo_resolve_manifest_graph(packages, packages, locked = locked, max_work = 31000)
units = answer.get("units", [])
app_units = [unit for unit in units if unit["package"][0] == "app"]
expected = sorted([p["name"] for p in libs])
result = repr((answer["status"], len(units), len(app_units) == 1 and sorted([d["package"][0] for d in app_units[0]["dependencies"]]) == expected))
"#,
    ))
    .unwrap();
    assert_eq!(answer, r#"("resolved", 129, True)"#);
}

#[test]
fn cargo_contexts_platform_predicates_match_native_cargo_grammar_and_activation() {
    for (condition, valid) in [
        ("", true),
        ("cfg(true)", true),
        ("cfg(false)", true),
        ("cfg(r#unix)", true),
        ("cfg(r#true)", true),
        ("cfg(r#all)", true),
        (
            "cfg(all(unix, not(windows), any(target_os = \"linux\", target_os = \"macos\"),))",
            true,
        ),
        ("cfg(all())", true),
        ("cfg(any())", true),
        ("cfg(target_os)", true),
        (r#"cfg(target_os = "lin\u0075x")"#, true),
        ("x86_64-unknown-linux-gnu", true),
        ("aarch64-apple-darwin", true),
        ("cfg(not(unix,))", false),
        ("cfg(unix,)", false),
        ("cfg(all(unix),)", false),
        ("cfg(cfg(unix))", false),
        ("cfg(1unix)", false),
        ("cfg(all)", false),
        ("cfg(\tunix)", false),
    ] {
        let body =
            format!("[target.{condition:?}.dependencies]\ncommon = {{ path = '../common' }}\n");
        let fixture = ContextFixture::new("2", &["app"], &[("app", &body), ("common", "")]);
        let native = Command::new("cargo")
            .args([
                "tree",
                "--offline",
                "--target",
                "x86_64-unknown-linux-gnu",
                "-p",
                "app",
            ])
            .current_dir(fixture.root.path())
            .env("CARGO_HOME", fixture.root.path().join("home"))
            .output()
            .unwrap();
        assert_eq!(
            native.status.success(),
            valid,
            "{condition}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        let actual = eval_prelude_source_to_repr(format!(
            "{}\nresult = repr(_cargo_platform_matches({condition:?}, {{\"triple\": \"x86_64-unknown-linux-gnu\", \"cfg\": {{\"unix\": [], \"target_os\": [\"linux\"]}}}}, [10000]))\n",
            all_prelude_source(),
        ));
        if valid {
            assert_eq!(
                actual.unwrap(),
                if String::from_utf8_lossy(&native.stdout).contains("common v") {
                    "True"
                } else {
                    "False"
                },
                "{condition}"
            );
        } else {
            assert!(
                actual.is_err(),
                "accepted invalid condition {condition}: {actual:?}"
            );
        }
    }
}

#[test]
fn cargo_contexts_inactive_optional_entries_do_not_activate_active_alias_features() {
    for resolver in ["1", "2", "3"] {
        let fixture = ContextFixture::new(
            resolver,
            &["app"],
            &[
                (
                    "app",
                    "[dependencies]\nfoo = { path = '../foo' }\nother = { path = '../other', optional = true }\n[target.'cfg(windows)'.dependencies]\nfoo = { path = '../foo', optional = true }\n[features]\ndefault = ['enable']\nenable = ['foo/f', 'other?/g']\nfoo = ['dep:foo', 'dep:other']\n",
                ),
                ("foo", "[features]\nf=[]\n"),
                ("other", "[features]\ng=[]\n"),
            ],
        );
        let native = fixture.native(&[
            "tree",
            "-p",
            "app",
            "--format",
            "{p}|{f}",
            "--edges",
            "normal,build",
            "--target",
            "x86_64-unknown-linux-gnu",
        ]);
        let text = String::from_utf8(native.stdout).unwrap();
        assert_eq!(text.contains("other v"), resolver == "1", "{text}");
        let answer = fixture.resolve(resolver, &["app"], false);
        assert_eq!(answer["status"], "resolved", "{answer}");
        let units = answer["units"].as_array().unwrap();
        assert_eq!(
            units.iter().any(|unit| unit["package"][0] == "other"),
            resolver == "1",
            "{answer}"
        );
        let app = units
            .iter()
            .find(|unit| unit["package"][0] == "app")
            .unwrap();
        assert_eq!(
            app["features"],
            if resolver == "1" {
                json!(["default", "enable", "foo"])
            } else {
                json!(["default", "enable"])
            }
        );
    }
}

#[test]
fn cargo_contexts_reactivate_a_package_with_a_large_feature_table_like_native_cargo() {
    let features = (0..400)
        .map(|index| format!("generated_feature_with_a_long_name_{index:03} = []\n"))
        .collect::<Vec<_>>()
        .concat();
    let users = (0..16)
        .map(|index| format!("user{index}"))
        .collect::<Vec<_>>();
    let app = users
        .iter()
        .map(|user| format!("{user} = {{ path = '../{user}' }}\n"))
        .collect::<Vec<_>>()
        .concat();
    let mut manifests = vec![
        ("app".to_owned(), format!("[dependencies]\n{app}")),
        ("wide".to_owned(), format!("[features]\n{features}")),
    ];
    for (index, user) in users.iter().enumerate() {
        manifests.push((
            user.clone(),
            format!(
                "[dependencies]\nwide = {{ path = '../wide', features = ['generated_feature_with_a_long_name_{index:03}'] }}\n"
            ),
        ));
    }
    let manifests = manifests
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect::<Vec<_>>();
    let fixture = ContextFixture::new("2", &["app"], &manifests);
    let native = fixture.native(&[
        "tree",
        "-p",
        "wide",
        "--format",
        "{f}",
        "--depth",
        "0",
        "--target",
        "x86_64-unknown-linux-gnu",
    ]);
    let mut expected = String::from_utf8(native.stdout)
        .unwrap()
        .trim()
        .split(',')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(expected.len(), users.len());
    let answer = fixture.resolve("2", &["app"], false);
    assert_eq!(answer["status"], "resolved", "{answer}");
    let wide = answer["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["package"][0] == "wide")
        .unwrap();
    assert_eq!(wide["features"], json!(expected));
}

#[test]
fn cargo_contexts_only_activate_development_dependencies_of_selected_members() {
    for resolver in ["1", "2", "3"] {
        for dev in [false, true] {
            for roots in [&["app"][..], &["app", "member"][..]] {
                let fixture = ContextFixture::new(
                    resolver,
                    &["app", "member", "common"],
                    &[
                        (
                            "app",
                            "[dependencies]\nmember = { path = '../member' }\ncommon = { path = '../common' }\n",
                        ),
                        (
                            "member",
                            "[dev-dependencies]\ncommon = { path = '../common', features = ['dev'] }\n",
                        ),
                        ("common", "[features]\ndev=[]\n"),
                    ],
                );
                let mut args = vec![
                    "tree",
                    "--format",
                    "{p}|{f}",
                    "--edges",
                    if dev {
                        "normal,build,dev"
                    } else {
                        "normal,build"
                    },
                ];
                for name in roots {
                    args.extend(["-p", name]);
                }
                let native = fixture.native(&args);
                let text = String::from_utf8(native.stdout).unwrap();
                let enabled = roots.len() == 2 && (dev || resolver == "1");
                assert_eq!(
                    text.contains("|dev"),
                    enabled,
                    "resolver={resolver} dev={dev} roots={roots:?}: {text}"
                );
                let answer = fixture.resolve(resolver, roots, dev);
                assert_eq!(answer["status"], "resolved", "{answer}");
                let units = answer["units"].as_array().unwrap();
                let common = units
                    .iter()
                    .find(|unit| unit["package"][0] == "common")
                    .unwrap();
                assert_eq!(
                    common["features"],
                    if enabled { json!(["dev"]) } else { json!([]) },
                    "resolver={resolver} dev={dev} roots={roots:?}"
                );
                let member = units
                    .iter()
                    .find(|unit| unit["package"][0] == "member")
                    .unwrap();
                assert_eq!(
                    member["dependencies"].as_array().unwrap().len(),
                    usize::from(roots.len() == 2 && dev)
                );
            }
        }
    }
}

#[test]
fn cargo_contexts_selected_proc_macro_roots_also_contribute_normal_features() {
    for roots in [&["app"][..], &["app", "macros"][..]] {
        let fixture = ContextFixture::new(
            "2",
            &["app", "macros", "common"],
            &[
                (
                    "app",
                    "[dependencies]\ncommon = { path = '../common', features = ['app'] }\nmacros = { path = '../macros' }\n",
                ),
                (
                    "macros",
                    "[lib]\nproc-macro = true\n[dependencies]\ncommon = { path = '../common', features = ['macro'] }\n",
                ),
                ("common", "[features]\napp=[]\nmacro=[]\n"),
            ],
        );
        let mut args = vec!["tree", "--format", "{p}|{f}", "--edges", "normal,build"];
        for name in roots {
            args.extend(["-p", name]);
        }
        let native = fixture.native(&args);
        let text = String::from_utf8(native.stdout).unwrap();
        assert!(
            text.contains(if roots.len() == 1 {
                "|app\n"
            } else {
                "|app,macro\n"
            }),
            "{text}"
        );
        let answer = fixture.resolve("2", roots, false);
        assert_eq!(answer["status"], "resolved", "{answer}");
        let units = answer["units"].as_array().unwrap();
        let target = units
            .iter()
            .find(|unit| unit["package"][0] == "common" && unit["context"] == "target")
            .unwrap();
        assert_eq!(
            target["features"],
            if roots.len() == 1 {
                json!(["app"])
            } else {
                json!(["app", "macro"])
            }
        );
        assert!(!units
            .iter()
            .any(|unit| unit["package"][0] == "macros" && unit["context"] == "target"));
    }
}

#[test]
fn cargo_contexts_preserve_native_development_cycles_in_the_package_graph() {
    let fixture = ContextFixture::new(
        "2",
        &["app"],
        &[
            (
                "app",
                "[dev-dependencies]\nhelper = { path = '../helper' }\n",
            ),
            ("helper", "[dependencies]\napp = { path = '../app' }\n"),
        ],
    );
    fixture.native(&["check", "-p", "app", "--tests"]);
    let answer = fixture.resolve("2", &["app"], true);
    assert_eq!(answer["status"], "resolved", "{answer}");
    assert_eq!(answer["unchanged"], true);
    let units = answer["units"].as_array().unwrap();
    assert_eq!(units.len(), 2, "{units:?}");
    let app = units
        .iter()
        .find(|unit| unit["package"][0] == "app")
        .unwrap();
    let helper = units
        .iter()
        .find(|unit| unit["package"][0] == "helper")
        .unwrap();
    assert_eq!(app["dependencies"][0]["package"][0], "helper");
    assert_eq!(helper["dependencies"][0]["package"][0], "app");
    let ordinary = fixture.resolve("2", &["app"], false);
    assert_eq!(ordinary["status"], "resolved", "{ordinary}");
    assert_eq!(ordinary["units"].as_array().unwrap().len(), 1);
    assert_eq!(ordinary["units"][0]["dependencies"], json!([]));
}

#[test]
fn cargo_contexts_match_native_compilation_through_optional_diamonds_and_proc_macros() {
    for resolver in ["1", "2", "3"] {
        let fixture = ContextFixture::new(
            resolver,
            &["app", "unused"],
            &[
                (
                    "app",
                    "[dependencies]\nleft = { path = '../left' }\nright = { path = '../right' }\nmacros = { path = '../macros' }\n",
                ),
                (
                    "left",
                    "[dependencies]\ncommon = { path = '../common', optional = true, default-features = false, features = ['left'] }\n[features]\ndefault = ['activate', 'common?/weak']\nactivate = ['dep:common']\n",
                ),
                (
                    "right",
                    "[dependencies]\ncommon = { path = '../common', default-features = false, features = ['right'] }\n[features]\ndefault = ['common/forwarded']\n",
                ),
                (
                    "macros",
                    "[lib]\nproc-macro = true\n[dependencies]\ncommon = { path = '../common', default-features = false, features = ['macro'] }\n",
                ),
                (
                    "unused",
                    "[dependencies]\ncommon = { path = '../common', features = ['unused'] }\n",
                ),
                (
                    "common",
                    "[features]\nleft=[]\nright=[]\nweak=[]\nforwarded=[]\nmacro=[]\nunused=[]\n",
                ),
            ],
        );
        let native = fixture.native(&["check", "-p", "app", "--message-format=json"]);
        let mut expected = String::from_utf8(native.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|event| {
                event["reason"] == "compiler-artifact"
                    && event["target"]["kind"] != json!(["custom-build"])
            })
            .map(|event| json!([event["target"]["name"], event["features"]]))
            .collect::<Vec<_>>();
        expected.sort_by_key(serde_json::Value::to_string);
        expected.dedup();
        let answer = fixture.resolve(resolver, &["app"], false);
        assert_eq!(answer["status"], "resolved", "{answer}");
        assert_eq!(answer["unchanged"], true);
        let mut actual = answer["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|unit| json!([unit["package"][0], unit["features"]]))
            .collect::<Vec<_>>();
        actual.sort_by_key(serde_json::Value::to_string);
        actual.dedup();
        assert_eq!(actual, expected, "resolver={resolver}");
        let units = answer["units"].as_array().unwrap();
        let macros = units
            .iter()
            .find(|unit| unit["package"][0] == "macros")
            .unwrap();
        assert_eq!(macros["context"], "host");
        assert_eq!(macros["dependencies"][0]["context"], "host");
        assert!(!units.iter().any(|unit| unit["package"][0] == "unused"));
        let left = units
            .iter()
            .find(|unit| unit["package"][0] == "left")
            .unwrap();
        assert_eq!(left["dependencies"][0]["package"][0], "common");
        assert_eq!(left["dependencies"][0]["context"], "target");
    }
}

#[test]
fn cargo_contexts_selected_build_dependencies_do_not_compile_host_development_edges() {
    for resolver in ["1", "2", "3"] {
        let fixture = ContextFixture::new(
            resolver,
            &["app", "member"],
            &[
                (
                    "app",
                    "[build-dependencies]\nmember = { path = '../member' }\n[dependencies]\ncommon = { path = '../common', features = ['app'] }\n",
                ),
                (
                    "member",
                    "[dependencies]\ncommon = { path = '../common', features = ['member'] }\n[dev-dependencies]\ndev_only = { path = '../dev_only' }\n",
                ),
                (
                    "dev_only",
                    "[dependencies]\ncommon = { path = '../common', features = ['dev'] }\n",
                ),
                ("common", "[features]\napp=[]\nmember=[]\ndev=[]\n"),
            ],
        );
        let native = fixture.native(&[
            "test",
            "--workspace",
            "--no-run",
            "--message-format=json",
            "-vv",
        ]);
        let commands = String::from_utf8(native.stderr).unwrap();
        let member_commands = commands
            .lines()
            .filter(|line| line.contains("--crate-name member "))
            .collect::<Vec<_>>();
        let library_commands = member_commands
            .iter()
            .filter(|line| !line.contains(" --test "))
            .collect::<Vec<_>>();
        let test_commands = member_commands
            .iter()
            .filter(|line| line.contains(" --test "))
            .collect::<Vec<_>>();
        assert!(!library_commands.is_empty(), "{commands}");
        assert!(!test_commands.is_empty(), "{commands}");
        assert!(
            library_commands
                .iter()
                .all(|line| !line.contains("--extern dev_only=")),
            "{commands}"
        );
        assert!(
            test_commands
                .iter()
                .all(|line| line.contains("--extern dev_only=")),
            "{commands}"
        );
        let mut expected = String::from_utf8(native.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|event| {
                event["reason"] == "compiler-artifact"
                    && event["target"]["name"] == "common"
                    && event["target"]["kind"] == json!(["lib"])
            })
            .map(|event| event["features"].clone())
            .collect::<Vec<_>>();
        expected.sort_by_key(serde_json::Value::to_string);
        expected.dedup();
        let answer = fixture.resolve(resolver, &["app", "member"], true);
        assert_eq!(answer["status"], "resolved", "{answer}");
        let mut actual = answer["units"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|unit| unit["package"][0] == "common")
            .map(|unit| unit["features"].clone())
            .collect::<Vec<_>>();
        actual.sort_by_key(serde_json::Value::to_string);
        actual.dedup();
        assert_eq!(actual, expected, "resolver={resolver}");
        assert!(
            !answer["units"]
                .as_array()
                .unwrap()
                .iter()
                .any(|unit| unit["package"][0] == "dev_only" && unit["context"] == "host"),
            "resolver={resolver}: {answer}"
        );
    }
}

#[test]
fn cargo_contexts_match_native_host_target_and_development_feature_separation() {
    for resolver in ["1", "2", "3"] {
        for dev in [false, true] {
            let fixture = TempDir::new().unwrap();
            for path in ["src", "common/src"] {
                std::fs::create_dir_all(fixture.path().join(path)).unwrap();
                std::fs::write(fixture.path().join(path).join("lib.rs"), "").unwrap();
            }
            let manifest = format!(
                r#"
[workspace]
resolver = "{resolver}"
exclude = ["common"]
[package]
name = "app"
version = "1.0.0"
edition = "2021"
[dependencies]
renamed = {{ package = "common", path = "common", default-features = false, features = ["normal"] }}
[build-dependencies]
renamed = {{ package = "common", path = "common", default-features = false, features = ["host"] }}
[dev-dependencies]
renamed = {{ package = "common", path = "common", default-features = false, features = ["dev"] }}
[target.'cfg(target_os = "windows")'.dependencies]
renamed = {{ package = "common", path = "common", default-features = false, features = ["foreign"] }}
"#
            );
            let common = "[package]\nname='common'\nversion='1.0.0'\nedition='2021'\n[features]\nnormal=[]\nhost=[]\ndev=[]\nforeign=[]\n";
            std::fs::write(fixture.path().join("Cargo.toml"), &manifest).unwrap();
            std::fs::write(fixture.path().join("common/Cargo.toml"), common).unwrap();
            let output = Command::new("cargo")
                .args([
                    "tree",
                    "--offline",
                    "--prefix",
                    "none",
                    "--format",
                    "{p}|{f}",
                    "--edges",
                    if dev {
                        "normal,build,dev"
                    } else {
                        "normal,build"
                    },
                ])
                .current_dir(fixture.path())
                .env("CARGO_HOME", fixture.path().join("home"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let mut native = String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .filter(|line| line.starts_with("common v1.0.0 "))
                .map(|line| {
                    line.split_once('|')
                        .unwrap()
                        .1
                        .trim_end_matches(" (*)")
                        .to_owned()
                })
                .collect::<Vec<_>>();
            native.sort();
            native.dedup();
            let answer: serde_json::Value = serde_json::from_str(&eval_prelude_source_to_repr(format!(r#"
{prelude}
root = dict(_cargo_manifest_package(toml_decode({manifest:?}), ""), source = "path+root", workspace_member = True)
common = dict(_cargo_manifest_package(toml_decode({common:?}), "common"), source = "path+common")
root["dependencies"] = [dict(dep, source = "path+common") for dep in root["dependencies"]]
before = repr((root, common))
answer = _cargo_resolve_manifest_graph([root, common], [{{"name": "app", "source": "path+root"}}], resolver = {resolver:?}, host = {{"triple": "x86_64-unknown-linux-gnu", "cfg": {{"target_os": ["linux"]}}}}, target = {{"triple": "x86_64-unknown-linux-gnu", "cfg": {{"target_os": ["linux"]}}}}, dev_units = {dev})
result = _json_encode({{"status": answer["status"], "features": sorted(_unique([",".join(unit["features"]) for unit in answer.get("units", []) if unit["package"][0] == "common"])), "unchanged": before == repr((root, common))}})
"#, prelude=all_prelude_source(), dev=if dev {"True"} else {"False"})).unwrap()).unwrap();
            assert_eq!(answer["status"], "resolved", "{answer}");
            assert_eq!(
                answer["features"],
                json!(native),
                "resolver={resolver} dev={dev}"
            );
            assert_eq!(answer["unchanged"], true);
        }
    }
}

// Workspace crates demand each selected registry crate through a
// `cargo_compile_unit` boundary, and hand-written ones through a dependency set.
// If either waited for the crates' full output, every workspace crate would
// start only after its dependencies' codegen, where Cargo starts it at their
// `.rmeta`.
#[test]
fn cargo_dependency_boundaries_release_at_early_outputs() {
    let answer = eval_prelude_source_to_repr(format!(
        "{prelude}\nresult = _json_encode([kind[\"accepts_ready_dependencies\"] for kind in [cargo_compile_unit, cargo_dependencies, cargo_dependency_set]])\n",
        prelude = all_prelude_source()
    ))
    .unwrap();
    assert_eq!(answer, "[true,true,true]");
}

// Each Cargo lowering solves the whole graph again, so consumers that wait on
// the same archives share one lowering. A consumer must still wait only on the
// archives its own slice needs, or a slow unrelated download would hold it.
#[test]
fn cargo_consumers_with_the_same_archives_share_one_lowering() {
    let answer: serde_json::Value = serde_json::from_str(&eval_prelude_source_to_repr(format!(
        r#"{prelude}
a = ("a", "1.0.0", "path+/elsewhere/a")
b = ("b", "1.0.0", "path+/elsewhere/b")
x = ("x", "1.0.0", "registry+https://example.invalid/index")
y = ("y", "1.0.0", "registry+https://example.invalid/index")
deps = {{a: [x, y], b: [y], x: [], y: []}}
def package(identity):
    return {{"name": identity[0], "version": identity[1], "source": identity[2], "workspace_member": identity[2].startswith("path+"), "targets": [], "dependencies": [{{"cargo_kind": None}} for _ in deps[identity]], "dependency_edges": [{{"slot": slot, "package": list(child)}} for slot, child in enumerate(deps[identity])]}}
packages = [package(identity) for identity in [a, b, x, y]]
units = [{{"package": list(identity), "context": "target", "features": [], "dependencies": [{{"slot": slot, "package": list(child), "context": "target"}} for slot, child in enumerate(deps[identity])]}} for identity in [a, b, x, y]]
answer = {{"selection": {{"packages": packages}}, "units": units, "build_units": units, "packages": packages}}
args = {{
    "ctx": {{"label": {{"name": "ws", "id": "ws"}}, "attr": {{}}}},
    "consumers": [{{"identity": list(a), "name": "a", "promises": {{"a": "rust_library"}}}}, {{"identity": list(b), "name": "b", "promises": {{"b": "rust_library"}}}}],
    "packages": packages,
    "split_host": False,
    "acquisitions": [{{"producer": "fetch_x", "identity": list(x)}}, {{"producer": "fetch_y", "identity": list(y)}}],
    "definitions": "ws_definitions",
}}
lowerings = [{{"after": request["after"], "consumers": sorted([lowering["consumer"] or lowering["ready"] for lowering in _cargo_unpack_args(request["args"]).get("lowerings") or [_cargo_unpack_args(request["args"])]])}} for request in _cargo_graph_consumer_lowering(args, answer) if request["implementation"] == "cargo_graph_lower"]
result = _json_encode(sorted(lowerings, key = lambda lowering: lowering["after"]))
"#,
        prelude = all_prelude_source()
    ))
    .unwrap())
    .unwrap();
    assert_eq!(answer.as_array().map(Vec::len), Some(3), "{answer}");
    let waits = answer
        .as_array()
        .unwrap()
        .iter()
        .map(|lowering| {
            (
                lowering["after"].clone(),
                lowering["consumers"].as_array().unwrap().len(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        waits,
        vec![
            (json!(["./fetch_x"]), 1),
            (json!(["./fetch_x", "./fetch_y"]), 1),
            (json!(["./fetch_y"]), 2),
        ],
        "{answer}"
    );
    let shared = &answer.as_array().unwrap()[2]["consumers"];
    assert!(shared.as_array().unwrap().contains(&json!("b")), "{answer}");
}
