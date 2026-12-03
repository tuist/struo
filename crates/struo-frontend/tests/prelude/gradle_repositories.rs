use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::gradle_dependencies::eval;

fn plan(repositories: &Value, responses: &Value) -> Result<Value, String> {
    eval(&format!(
        "gradle_repository_descriptor(\"g:lib:1\", json_decode({}), json_decode({}))",
        Value::from(repositories.to_string()),
        Value::from(responses.to_string()),
    ))
    .map(|value| value["output"].clone())
}

#[test]
fn gradle_acquisition_trusts_consumed_metadata_not_redirect_only_poms() {
    let verification = format!("<verification-metadata><components><component group=\"g\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.module\"><sha256 value=\"4ca75fba2b04c9e9fade489d5cef3a05498b9992f7f3f46377e026800f8b9f31\"/></artifact><artifact name=\"lib-1.jar\"><sha256 value=\"{}\"/></artifact></component></components></verification-metadata>", "ab".repeat(32));
    let begin = |verification: &str| {
        super::gradle_dependencies::resolve(&[("gradle/verification-metadata.xml", verification)], &json!({"metadata_mode":"repository","metadata_refresh":"redirect-test","lock_mode":"update","requirements":{"compile":["g:lib:1"]},"configuration_attributes":{"compile":{"org.gradle.usage":"java-api"}},"repositories":["https://repo.example"],"artifacts":{}})).unwrap()
    };
    let pending = begin(&verification);
    let continue_response = |pending: &Value, status: &str, source: &str| {
        let request = &pending["deferred"][0];
        let producer = request["after"][0]
            .as_str()
            .unwrap()
            .trim_start_matches("./");
        let context = json!({"args":request["args"],"inputs":{producer:[{"kind":"tree","output":format!(".struo/out/{producer}/response"),"files":{"response.json":json!({"version":1,"status":status}).to_string(),"body":source}}]}});
        eval(&format!(
            "gradle_acquisition_continue(json_decode({}))",
            Value::from(context.to_string())
        ))
        .map(|value| value["output"].clone())
    };
    let redirect = "<project><!-- do_not_remove: published-with-gradle-metadata --><groupId>g</groupId><artifactId>lib</artifactId><version>1</version></project>";
    let redirected = continue_response(&pending, "found", redirect).unwrap();
    assert_eq!(
        redirected["targets"][0]["attrs"]["url"],
        "https://repo.example/g/lib/1/lib-1.module"
    );
    for (status, source) in [("not_found", ""), ("found", "{\"tampered\":true}")] {
        let error = continue_response(&redirected, status, source).unwrap_err();
        assert!(
            error.contains("gradle_metadata_unverified")
                || error.contains("gradle_metadata_invalid"),
            "{status}: {error}"
        );
    }
    let module = r#"{"formatVersion":"1.1","component":{"group":"g","module":"lib","version":"1"},"variants":[{"name":"api","attributes":{"org.gradle.usage":"java-api","org.gradle.category":"library"},"files":[{"name":"lib-1.jar","url":"lib-1.jar"}]}]}"#;
    assert!(continue_response(
        &redirected,
        "found",
        &module.replace("\"api\"", "\"changed\"")
    )
    .unwrap_err()
    .contains("gradle_metadata_unverified"));
    let resolved = continue_response(&redirected, "found", module).unwrap();
    assert!(resolved["deferred"].as_array().unwrap().is_empty());
    assert!(resolved["targets"]
        .as_array()
        .unwrap()
        .iter()
        .any(|target| target["kind"] == "gradle_classpath"));
    let plain = redirect.replace("<!-- do_not_remove: published-with-gradle-metadata -->", "");
    let error = continue_response(&pending, "found", &plain).unwrap_err();
    assert!(error.contains("gradle_metadata_unverified"), "{error}");
    let trusted = verification.replace("</component>", "<artifact name=\"lib-1.pom\"><sha256 value=\"55ecc5fe5c640d38a3a43ab4a96b52cc1791daea46bb0cd489119977f0ec007a\"/></artifact></component>");
    let trusted_pending = begin(&trusted);
    assert!(
        continue_response(&trusted_pending, "found", &plain).unwrap()["deferred"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let trusted_redirect = continue_response(&trusted_pending, "found", redirect).unwrap();
    assert!(continue_response(&trusted_redirect, "not_found", "")
        .unwrap_err()
        .contains("gradle_metadata_unverified"));
    let hostile = redirect.replace("</project>", "<parent><groupId>evil</groupId><artifactId>parent</artifactId><version>9</version></parent><distributionManagement><relocation><groupId>evil</groupId><artifactId>relocated</artifactId></relocation></distributionManagement><url>https://evil.example/other.module</url></project>");
    let redirected = continue_response(&pending, "found", &hostile).unwrap();
    assert_eq!(
        redirected["targets"][0]["attrs"]["url"],
        "https://repo.example/g/lib/1/lib-1.module"
    );
    let resolved = continue_response(&redirected, "found", module).unwrap();
    assert!(resolved["deferred"].as_array().unwrap().is_empty());
    assert!(!resolved.to_string().contains("evil"));

    let child = "<project><parent><groupId>g</groupId><artifactId>parent</artifactId><version>1</version></parent><groupId>g</groupId><artifactId>lib</artifactId><version>1</version></project>";
    let parent = "<project><!-- do_not_remove: published-with-gradle-metadata --><groupId>g</groupId><artifactId>parent</artifactId><version>1</version><packaging>pom</packaging></project>";
    let trust = format!("<verification-metadata><components><component group=\"g\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.pom\"><sha256 value=\"{}\"/></artifact><artifact name=\"lib-1.jar\"><sha256 value=\"{}\"/></artifact></component><component group=\"g\" name=\"parent\" version=\"1\"><artifact name=\"parent-1.pom\"><sha256 value=\"{}\"/></artifact></component></components></verification-metadata>", hex::encode(Sha256::digest(child)), "ab".repeat(32), hex::encode(Sha256::digest(parent)));
    let child_loaded = continue_response(&begin(&trust), "found", child).unwrap();
    let parent_hint = continue_response(&child_loaded, "found", parent).unwrap();
    let origin_module = module.replace("\"lib\"", "\"parent\"");
    let settled = continue_response(&parent_hint, "found", &origin_module).unwrap();
    assert!(settled["deferred"].as_array().unwrap().is_empty());
    assert!(continue_response(
        &child_loaded,
        "found",
        &parent.replace("<packaging>pom</packaging>", "<packaging>jar</packaging>")
    )
    .and_then(|pending| continue_response(&pending, "found", &origin_module))
    .unwrap_err()
    .contains("gradle_metadata_unverified"));
}

#[test]
fn repository_default_is_pom_first_and_only_absence_advances_the_origin() {
    let repositories = json!(["https://first.example/maven", "https://second.example"]);
    let first = "https://first.example/maven/g/lib/1/lib-1.pom";
    let second = "https://second.example/g/lib/1/lib-1.pom";
    let pending = plan(&repositories.clone(), &json!({})).unwrap();
    assert_eq!(pending["request"]["url"], first);
    assert_eq!(pending["request"]["kind"], "pom");
    let pending = plan(
        &repositories.clone(),
        &json!({first: {"status": "not_found"}}),
    )
    .unwrap();
    assert_eq!(pending["request"]["url"], second);
    assert_eq!(pending["observations"], json!([first, second]));
    let selected = plan(
        &repositories.clone(),
        &json!({
            first: {"status": "found", "path": "first.pom"},
            second: {"status": "found", "path": "second.pom"}
        }),
    )
    .unwrap();
    assert_eq!(selected["selected"]["path"], "first.pom");
    assert_eq!(
        selected["selected"]["artifact_base"],
        "https://first.example/maven/g/lib/1/"
    );
    assert_eq!(selected["observations"], json!([first]));
    for status in [
        "unauthorized",
        "transport_error",
        "integrity_error",
        "malformed",
    ] {
        let error = plan(&repositories.clone(), &json!({first: {"status": status}})).unwrap_err();
        assert!(
            error.contains("gradle_repository_response_failed"),
            "{error}"
        );
    }
}

#[test]
fn native_descriptor_sources_have_fixed_precedence_and_redirects_stay_in_the_origin() {
    let repositories = json!([{"url": "https://first.example", "metadata_sources": ["mavenPom", "gradleMetadata"]}, "https://second.example"]);
    let pom = "https://first.example/g/lib/1/lib-1.pom";
    let module = "https://first.example/g/lib/1/lib-1.module";
    let initial = plan(&repositories.clone(), &json!({})).unwrap();
    assert_eq!(initial["request"]["url"], module);
    let selected = plan(
        &repositories,
        &json!({
            module: {"status": "found", "path": "chosen.module"},
            pom: {"status": "found", "path": "ignored.pom"}
        }),
    )
    .unwrap();
    assert_eq!(selected["selected"]["path"], "chosen.module");
    let repositories = json!(["https://first.example", "https://second.example"]);
    let pending = plan(
        &repositories.clone(),
        &json!({pom: {"status": "found", "path": "first.pom", "redirect": true}}),
    )
    .unwrap();
    assert_eq!(pending["request"]["url"], module);
    let selected = plan(
        &repositories.clone(),
        &json!({
            pom: {"status": "found", "path": "first.pom", "redirect": true},
            module: {"status": "not_found"}
        }),
    )
    .unwrap();
    assert_eq!(selected["selected"]["path"], "first.pom");
    assert_eq!(selected["selected"]["kind"], "pom");
    let selected = plan(
        &repositories,
        &json!({
            pom: {"status": "found", "path": "first.pom", "redirect": true},
            module: {"status": "found", "path": "redirect.module"}
        }),
    )
    .unwrap();
    assert_eq!(selected["selected"]["path"], "redirect.module");
    assert_eq!(selected["selected"]["repository"], 0);
}

#[test]
fn content_filters_and_metadata_policy_do_not_probe_ineligible_sources() {
    let repositories = json!([
        {"url": "https://excluded.example", "exclude_modules": ["g:lib"]},
        {"url": "https://other.example", "include_groups": ["other"]},
        {"url": "https://snapshots.example", "snapshots_only": true},
        {"url": "https://chosen.example", "metadata_sources": ["artifact", "mavenPom"], "ignore_gradle_metadata_redirection": true}
    ]);
    let pom = "https://chosen.example/g/lib/1/lib-1.pom";
    let initial = plan(&repositories.clone(), &json!({})).unwrap();
    assert_eq!(initial["request"]["url"], pom);
    assert_eq!(initial["observations"], json!([pom]));
    let selected = plan(
        &repositories.clone(),
        &json!({pom: {"status": "found", "path": "chosen.pom", "redirect": true}}),
    )
    .unwrap();
    assert_eq!(selected["selected"]["kind"], "pom");
    let pending = plan(
        &repositories.clone(),
        &json!({pom: {"status": "not_found"}}),
    )
    .unwrap();
    assert_eq!(pending["request"]["kind"], "artifact");
    assert_eq!(
        pending["request"]["url"],
        "https://chosen.example/g/lib/1/lib-1.jar"
    );
    let missing = plan(
        &repositories,
        &json!({
            pom: {"status": "not_found"},
            "https://chosen.example/g/lib/1/lib-1.jar": {"status": "not_found"}
        }),
    )
    .unwrap();
    assert_eq!(missing["missing"], true);
    for repository in [
        json!({"url": "https://repo.example", "include_groups_regex": ["g.*"]}),
        json!({"url": "https://repo.example", "metadata_sources": ["unknown"]}),
    ] {
        let error = plan(&json!([repository]), &json!({})).unwrap_err();
        assert!(
            error.contains("gradle_repository_policy_unsupported"),
            "{error}"
        );
    }
}

#[test]
fn artifact_derived_metadata_waits_for_real_descriptors_in_later_repositories() {
    let repositories = json!([{"url": "https://first.example", "metadata_sources": ["artifact"]}, "https://second.example"]);
    let first = "https://first.example/g/lib/1/lib-1.jar";
    let second = "https://second.example/g/lib/1/lib-1.pom";
    let responses = json!({first: {"status": "found", "path": "first.jar"}});
    let pending = plan(&repositories.clone(), &responses.clone()).unwrap();
    assert_eq!(pending["request"]["url"], second);
    let mut responses = responses;
    responses[second] = json!({"status": "found", "path": "second.pom"});
    let selected = plan(&repositories.clone(), &responses.clone()).unwrap();
    assert_eq!(selected["selected"]["path"], "second.pom");
    responses[second] = json!({"status": "not_found"});
    let fallback = plan(&repositories, &responses).unwrap();
    assert_eq!(fallback["selected"]["path"], "first.jar");
    assert_eq!(fallback["observations"], json!([first, second]));
}

#[test]
fn parent_pom_reads_first_select_component_origin_using_native_source_policy() {
    let repositories = json!([{"url": "https://first.example", "metadata_sources": ["gradleMetadata"]}, "https://second.example"]);
    let module = "https://first.example/g/lib/1/lib-1.module";
    let pom = "https://first.example/g/lib/1/lib-1.pom";
    let select = |responses: Value| {
        eval(&format!(
        "gradle_repository_descriptor(\"g:lib:1\", json_decode({}), json_decode({}), descriptor = \"pom\")",
        Value::from(repositories.to_string()), Value::from(responses.to_string())
    )).map(|value| value["output"].clone()).unwrap()
    };
    assert_eq!(select(json!({}))["request"]["url"], module);
    let pending = select(json!({module: {"status": "found", "path": "first.module"}}));
    assert_eq!(pending["request"]["url"], pom);
    let missing = select(json!({
        module: {"status": "found", "path": "first.module"},
        pom: {"status": "not_found"},
        "https://second.example/g/lib/1/lib-1.pom": {"status": "found", "path": "wrong.pom"}
    }));
    assert_eq!(missing["missing"], true);
    assert_eq!(missing["observations"], json!([module, pom]));
    let selected = select(json!({
        module: {"status": "not_found"},
        pom: {"status": "found", "path": "wrong.pom"},
        "https://second.example/g/lib/1/lib-1.pom": {"status": "found", "path": "second.pom"}
    }));
    assert_eq!(selected["selected"]["path"], "second.pom");
}

#[test]
fn repository_planning_bounds_strings_before_constructing_requests() {
    let error = eval(&format!(
        "gradle_repository_descriptor({}, [\"https://repo.example\"], {{}})",
        Value::from(format!("g:{}:1", "x".repeat(4097)))
    ))
    .unwrap_err();
    assert!(error.contains("gradle_resolution_limit"), "{error}");
    for repository in [
        json!({"url": format!("https://repo.example/{}", "x".repeat(8193))}),
        json!({"url": "https://repo.example", "include_modules": ["x".repeat(4097)]}),
    ] {
        let error = plan(&json!([repository]), &json!({})).unwrap_err();
        assert!(error.contains("gradle_resolution_limit"), "{error}");
    }
    let error = plan(
        &json!([{"url": "https://repo.example", "exclude_groups": vec!["x".repeat(4096); 257]}]),
        &json!({}),
    )
    .unwrap_err();
    assert!(error.contains("gradle_resolution_limit"), "{error}");
    assert!(eval(&format!(
        "gradle_repository_descriptor({}, [\"https://repo.example\"], {{}})",
        Value::from(format!("g:{}:1", "x".repeat(4092)))
    ))
    .is_ok());
}

#[test]
#[ignore = "requires Gradle; set STRUO_TEST_GRADLE to its executable"]
fn native_gradle_confirms_descriptor_precedence_fallback_and_component_origin() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    for name in ["defaulted", "redirected", "fallback", "explicit", "origin"] {
        let directory = root.join(format!("first/g/{name}/1"));
        std::fs::create_dir_all(&directory).unwrap();
        let marker = if ["redirected", "fallback"].contains(&name) {
            "<!-- do_not_remove: published-with-gradle-metadata -->"
        } else {
            ""
        };
        std::fs::write(directory.join(format!("{name}-1.pom")), format!("<project>{marker}<modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>{name}</artifactId><version>1</version><dependencies><dependency><groupId>g</groupId><artifactId>leaf</artifactId><version>1</version></dependency></dependencies></project>")).unwrap();
        if name != "fallback" && name != "origin" {
            let module = json!({"component": {"group": "g", "module": name, "version": "1"}, "variants": [{"name": "runtime", "attributes": {"org.gradle.usage": "java-runtime"}, "dependencies": [{"group": "g", "module": "leaf", "version": {"requires": "2"}}], "files": [{"name": format!("{name}-1.jar"), "url": format!("{name}-1.jar")}]}]});
            std::fs::write(
                directory.join(format!("{name}-1.module")),
                format!("{{\"formatVersion\":\"1.1\",{}", &module.to_string()[1..]),
            )
            .unwrap();
        }
        let artifact_directory = if name == "origin" {
            root.join("second/g/origin/1")
        } else {
            directory
        };
        std::fs::create_dir_all(&artifact_directory).unwrap();
        std::fs::write(artifact_directory.join(format!("{name}-1.jar")), []).unwrap();
    }
    for version in ["1", "2"] {
        let directory = root.join(format!("second/g/leaf/{version}"));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(format!("leaf-{version}.pom")), format!("<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>leaf</artifactId><version>{version}</version></project>")).unwrap();
        std::fs::write(directory.join(format!("leaf-{version}.jar")), []).unwrap();
    }
    for (repository, version) in [("first", "1"), ("second", "2")] {
        let parent = root.join(format!("{repository}/g/parent/1"));
        std::fs::create_dir_all(&parent).unwrap();
        std::fs::write(parent.join("parent-1.pom"), format!("<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>parent</artifactId><version>1</version><packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>leaf</artifactId><version>{version}</version></dependency></dependencies></dependencyManagement></project>")).unwrap();
        let provisional = root.join(format!("{repository}/g/provisional/1"));
        std::fs::create_dir_all(&provisional).unwrap();
        std::fs::write(provisional.join("provisional-1.jar"), []).unwrap();
        if repository == "second" {
            std::fs::write(provisional.join("provisional-1.pom"), "<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>provisional</artifactId><version>1</version><dependencies><dependency><groupId>g</groupId><artifactId>leaf</artifactId><version>2</version></dependency></dependencies></project>").unwrap();
        }
    }
    let parented = root.join("first/g/parented/1");
    std::fs::create_dir_all(&parented).unwrap();
    std::fs::write(parented.join("parented-1.pom"), "<project><modelVersion>4.0.0</modelVersion><parent><groupId>g</groupId><artifactId>parent</artifactId><version>1</version></parent><artifactId>parented</artifactId><dependencies><dependency><groupId>g</groupId><artifactId>leaf</artifactId></dependency></dependencies></project>").unwrap();
    std::fs::write(parented.join("parented-1.jar"), []).unwrap();
    std::fs::write(
        root.join("settings.gradle"),
        "rootProject.name = 'repository-policy'\n",
    )
    .unwrap();
    std::fs::write(root.join("build.gradle"), r#"
plugins { id 'java-base' }
repositories {
    maven { url = uri('first'); content { includeModule('g', 'provisional') }; metadataSources { artifact() } }
    maven { url = uri('first'); content { includeModule('g', 'parent') }; metadataSources { gradleMetadata() } }
    maven { url = uri('first'); content { excludeModule('g', 'explicit'); excludeModule('g', 'provisional'); excludeModule('g', 'parent') } }
    maven { url = uri('first'); content { includeModule('g', 'explicit') }; metadataSources { mavenPom(); gradleMetadata() } }
    maven { url = uri('second') }
}
['defaulted', 'redirected', 'fallback', 'explicit', 'origin', 'provisional', 'parented'].each { name ->
    configurations.create(name) { attributes { attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_RUNTIME)) } }
    dependencies.add(name, "g:${name}:1")
}
tasks.register('verify') { doLast {
    assert configurations.defaulted.files*.name == ['defaulted-1.jar', 'leaf-1.jar']
    assert configurations.redirected.files*.name == ['redirected-1.jar', 'leaf-2.jar']
    assert configurations.fallback.files*.name == ['fallback-1.jar', 'leaf-1.jar']
    assert configurations.explicit.files*.name == ['explicit-1.jar', 'leaf-2.jar']
    assert configurations.provisional.files*.name == ['provisional-1.jar', 'leaf-2.jar']
    assert configurations.parented.files*.name == ['parented-1.jar', 'leaf-2.jar']
    def failed = false
    try { configurations.origin.files } catch (org.gradle.api.artifacts.ResolveException expected) { failed = true }
    assert failed: 'The artifact must not fall through to the repository without its selected POM'
} }
"#).unwrap();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap_or_else(|_| "gradle".to_owned());
    let output = std::process::Command::new(gradle)
        .current_dir(root)
        .env("GRADLE_USER_HOME", root.join("gradle-home"))
        .args(["--offline", "--no-daemon", "--console=plain", "verify"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
