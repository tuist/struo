use serde_json::{json, Value};
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use struo_frontend::analysis::{globals_for_prelude, AnalysisEngine};

fn settings(files: &Value) -> Result<Value, String> {
    let source = format!(
        "{}\n{}\n{}\n{}\ndef _gradle_dsl_fail(path, detail):\n    fail('gradle_dsl_unsupported: ' + path + ': ' + detail)\ndef _diagnostic_fail(code, attribute, detail, repair):\n    fail(code + ': ' + detail)\nresult = _gradle_settings_document(json_decode({}))\n",
        include_str!("../prelude/gradle_syntax.star"),
        include_str!("../prelude/gradle_evaluation.star"),
        AnalysisEngine::new().unwrap().module_source(),
        include_str!("../prelude/gradle_settings.star"),
        json!(files.to_string()),
    );
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("settings.star", source, &Dialect::Standard)
            .map_err(|error| error.to_string())?;
        Evaluator::new(&module)
            .eval_module(ast, &globals_for_prelude())
            .map_err(|error| format!("{error:#}"))?;
        serde_json::from_str(&module.get("result").unwrap().to_json().unwrap())
            .map_err(|error| error.to_string())
    })
}

#[test]
fn gradle_settings_preserves_bootstrap_repositories_and_relocated_descriptors() {
    for (path, include) in [
        ("settings.gradle", "include ':api', ':app:nested'"),
        ("settings.gradle.kts", "include(\":api\", \"app:nested\")"),
    ] {
        let source = format!(
            r#"
pluginManagement {{ repositories {{ google(); mavenCentral(); gradlePluginPortal() }} }}
rootProject.name = "workspace"
{include}
project(":api").projectDir = file("libs/ignored/../api")
project(":api").buildFileName = "custom.gradle.kts"
dependencyResolutionManagement {{ repositories {{ maven {{ url = uri("https://repo.example/selected") }} }} }}
"#
        );
        let model = settings(&json!({path:source, "build.gradle.kts":"", "libs/api/custom.gradle.kts":"", "app/build.gradle.kts":""})).unwrap();
        assert_eq!(
            model["projects"],
            json!([
                {"path":":", "name":"workspace", "directory":"", "build_file":"build.gradle.kts"},
                {"path":":api", "name":"api", "directory":"libs/api", "build_file":"libs/api/custom.gradle.kts"},
                {"path":":app", "name":"app", "directory":"app", "build_file":"app/build.gradle.kts"},
                {"path":":app:nested", "name":"nested", "directory":"app/nested", "build_file":"app/nested/build.gradle"}
            ])
        );
        assert_eq!(
            model["plugin_repositories"]
                .as_array()
                .unwrap()
                .iter()
                .map(|repository| repository["url"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "https://dl.google.com/dl/android/maven2",
                "https://repo.maven.apache.org/maven2",
                "https://plugins.gradle.org/m2"
            ]
        );
        assert_eq!(
            model["dependency_repositories"][0]["url"],
            "https://repo.example/selected"
        );
    }
}

#[test]
fn gradle_settings_repository_modes_preserve_typed_last_assignment() {
    for path in ["settings.gradle", "settings.gradle.kts"] {
        let source = r"
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.PREFER_SETTINGS)
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositoriesMode.set(RepositoriesMode.PREFER_PROJECT)
    repositories { mavenCentral() }
}
";
        let model = settings(&json!({path:source})).unwrap();
        assert_eq!(model["repositories_mode"], "PREFER_PROJECT");
        for value in ["\"PREFER_SETTINGS\"", "RepositoriesMode.UNKNOWN", "true"] {
            let error = settings(&json!({path:format!("dependencyResolutionManagement {{ repositoriesMode.set({value}) }}")})).unwrap_err();
            assert!(error.contains("gradle_dsl_unsupported"), "{error}");
        }
    }
    assert_eq!(
        settings(&json!({})).unwrap()["repositories_mode"],
        "PREFER_PROJECT"
    );
}

#[test]
fn gradle_settings_does_not_ignore_plugins_policies_or_composite_builds() {
    for statement in [
        "plugins { id(\"unmodeled.settings\") }",
        "pluginManagement { includeBuild(\"build-logic\") }",
        "dependencyResolutionManagement { repositoriesMode.finalizeValue() }",
        "includeBuild(\"build-logic\")",
        "project(\":missing\").projectDir = file(\"libs\")",
        "include(\":api\"); project(\":api\").projectDir = file(\"../escape\")",
        "pluginManagement { repositories { maven { credentials { username = \"secret\" } } } }",
    ] {
        let error = settings(&json!({"settings.gradle.kts":statement})).unwrap_err();
        assert!(
            error.contains("gradle_dsl_unsupported"),
            "{statement}: {error}"
        );
    }
}

#[test]
#[ignore = "requires Gradle 8.14.3 on Java 17; set STRUO_TEST_GRADLE"]
fn gradle_settings_matches_native_project_associations_and_repository_order() {
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    let script = r#"
pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } }
rootProject.name = "differential"
include(":api", ":app:nested")
project(":api").projectDir = file("libs/api")
project(":api").buildFileName = "custom.gradle.kts"
"#;
    let root = tempfile::tempdir().unwrap();
    for directory in ["libs/api", "app/nested"] {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    std::fs::write(root.path().join("settings.gradle.kts"), script).unwrap();
    std::fs::write(root.path().join("build.gradle.kts"), "").unwrap();
    let oracle = root.path().join("oracle.gradle");
    std::fs::write(&oracle, r"
import groovy.json.JsonOutput
gradle.settingsEvaluated { settings ->
    def projects = []
    def visit
    visit = { p -> projects.add([path:p.path, name:p.name, directory:settings.settingsDir.toPath().relativize(p.projectDir.toPath()).toString().replace('\\', '/'), build_file:settings.settingsDir.toPath().relativize(new File(p.projectDir,p.buildFileName).toPath()).toString().replace('\\','/')]); p.children.each { visit(it) } }
    visit(settings.rootProject)
    println('STRUO_ORACLE=' + JsonOutput.toJson([projects:projects, plugin_repositories:settings.pluginManagement.repositories.collect { [url:it.url.toString().replaceAll('/$','')] }]))
}
").unwrap();
    let output = std::process::Command::new(gradle)
        .current_dir(root.path())
        .args([
            "--offline",
            "--no-daemon",
            "--no-watch-fs",
            "--max-workers=1",
            "--quiet",
            "--init-script",
        ])
        .arg(oracle)
        .arg("help")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let native: Value = serde_json::from_str(
        stdout
            .lines()
            .find_map(|line| line.strip_prefix("STRUO_ORACLE="))
            .unwrap(),
    )
    .unwrap();
    let owned = settings(&json!({"settings.gradle.kts":script, "build.gradle.kts":""})).unwrap();
    let normalize = |projects: &Value| {
        let mut projects = projects.as_array().unwrap().clone();
        projects.sort_by_key(|project| project["path"].as_str().unwrap().to_owned());
        projects
    };
    assert_eq!(
        normalize(&owned["projects"]),
        normalize(&native["projects"])
    );
    assert_eq!(
        owned["plugin_repositories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["url"])
            .collect::<Vec<_>>(),
        native["plugin_repositories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["url"])
            .collect::<Vec<_>>()
    );
}
