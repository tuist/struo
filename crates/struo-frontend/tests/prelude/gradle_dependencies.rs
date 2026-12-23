use serde_json::{json, Value};
use struo_frontend::analysis::{with_active_store, AnalysisOptions, AnalysisStore};

use super::eval_prelude_source_to_repr;

const LOCKFILE: &str = include_str!("../../../../fixtures/gradle_locked/gradle.lockfile");
const VERIFICATION: &str =
    include_str!("../../../../fixtures/gradle_locked/gradle/verification-metadata.xml");
const CATALOG: &str = include_str!("../../../../fixtures/gradle_locked/gradle/libs.versions.toml");

#[test]
fn gradle_helpers_load_through_selective_constructors_and_custom_references() {
    for kind in [
        "gradle_dependencies",
        "maven_artifact",
        "gradle_classpath",
        "gradle_metadata_response",
        "gradle_lock_update",
        "gradle_declarations",
        "gradle_workspace",
        "gradle_java_compile",
    ] {
        for custom in [false, true] {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(
                root.path().join("struo.star"),
                if custom {
                    "modules(paths = ['defs.star'])\n"
                } else {
                    ""
                },
            )
            .unwrap();
            if custom {
                std::fs::write(root.path().join("defs.star"), format!("def _custom(ctx):\n    return {kind}[\"impl\"](ctx)\ncustom_kind = target_kind(impl = _custom)\n")).unwrap();
            }
            let selected = if custom { "custom_kind" } else { kind };
            let engine = struo_frontend::analysis::AnalysisEngine::for_target_kinds(
                root.path(),
                AnalysisOptions::default(),
                &std::collections::BTreeSet::from([selected.to_string()]),
            )
            .unwrap_or_else(|error| panic!("kind={kind} custom={custom}: {error}"));
            assert!(engine.target_kind_has_impl(selected));
        }
    }
    for symbol in [
        "gradle_lockfile_encode",
        "gradle_repository_descriptor",
        "gradle_verification_metadata_encode",
    ] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            r#"modules(
    paths = ["defs.star"],
)
"#,
        )
        .unwrap();
        std::fs::write(root.path().join("defs.star"), format!("def _custom(ctx):\n    return {{\"helper\": str({symbol})}}\ncustom_kind = target_kind(impl = _custom)\n")).unwrap();
        let engine = struo_frontend::analysis::AnalysisEngine::for_target_kinds(
            root.path(),
            AnalysisOptions::default(),
            &std::collections::BTreeSet::from(["custom_kind".to_string()]),
        )
        .unwrap_or_else(|error| panic!("symbol={symbol}: {error}"));
        assert!(engine.target_kind_has_impl("custom_kind"));
    }
}

#[test]
fn gradle_helper_starters_load_without_diagnostics() {
    for kind in [
        "gradle_dependencies",
        "maven_artifact",
        "gradle_classpath",
        "gradle_metadata_response",
        "gradle_lock_update",
        "gradle_declarations",
        "gradle_java_compile",
    ] {
        let schema = struo_frontend::built_in_target_kind_schema(kind).unwrap();
        assert!(
            !schema.examples.is_empty(),
            "{kind} has no runnable starter"
        );
        for example in &schema.examples {
            let bundle = struo_frontend::load_target_kind_example(&schema, &example.slug).unwrap();
            let root = tempfile::tempdir().unwrap();
            for file in bundle.files {
                let path = root.path().join(&file.path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, file.decoded_contents().unwrap()).unwrap();
            }
            let graph = struo_frontend::load_graph_workspace(root.path()).unwrap();
            assert!(
                graph.iter().any(|target| target.kind == kind),
                "{} does not expose {kind}",
                example.slug
            );
            assert!(graph.iter().all(|target| target.diagnostics.is_empty()));
            assert!(struo_frontend::validate_workspace(root.path())
                .unwrap()
                .is_empty());
        }
    }
}

// Isolated declaration checks; CLI tests exercise the real download executor.
pub(super) fn eval(call: &str) -> Result<Value, String> {
    let source = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n_DOWNLOADS = []\ndef download(urls, destination, integrity, extract = None, identifier = None, display_name = None):\n    _DOWNLOADS.append({{\"urls\": urls, \"destination\": destination, \"integrity\": integrity, \"extract\": extract, \"identifier\": identifier}})\n_OUTPUT = {call}\nresult = _json_encode({{\"output\": _OUTPUT, \"downloads\": _DOWNLOADS}})\n",
        include_str!("../../prelude/common.star"),
        include_str!("../../prelude/gradle_lock.star"),
        include_str!("../../prelude/gradle_versions.star"),
        include_str!("../../prelude/gradle_repositories.star"),
        include_str!("../../prelude/gradle_pom_xml.star"),
        include_str!("../../prelude/gradle_pom.star"),
        include_str!("../../prelude/gradle_variants.star"),
        include_str!("../../prelude/gradle_selection.star"),
        include_str!("../../prelude/gradle_aar.star"),
        include_str!("../../prelude/gradle_acquisition.star"),
        include_str!("../../prelude/gradle_verification.star"),
        include_str!("../../prelude/gradle_publication.star"),
        concat!(include_str!("../../prelude/gradle_discovery.star"), "\n", include_str!("../../prelude/gradle_syntax.star"), "\n", include_str!("../../prelude/gradle_evaluation.star"), "\n", include_str!("../../prelude/gradle_settings.star"), "\n", include_str!("../../prelude/gradle_capture.star")),
        include_str!("../../prelude/gradle.star"),
        concat!(include_str!("../../prelude/gradle_java_configurations.star"), "\n", include_str!("../../prelude/gradle_java.star")),
        include_str!("../../prelude/gradle_project.star"),
    );
    eval_prelude_source_to_repr(source).map(|text| serde_json::from_str(&text).unwrap())
}

pub(super) fn resolve(files: &[(&str, &str)], attrs: &Value) -> Result<Value, String> {
    let mut attrs = attrs.clone();
    if attrs.get("artifacts").is_none() {
        attrs["artifacts"] = json!({"com.squareup.okio:okio": ""});
    }
    let files = files
        .iter()
        .map(|(path, contents)| (path.to_string(), Value::from(*contents)))
        .collect::<serde_json::Map<_, _>>();
    let ctx = json!({"label": {"package": "", "name": "deps", "id": "deps"}, "attr": attrs, "files": files});
    eval(&format!(
        "_gradle_dependencies_resolver(json_decode({}))",
        Value::from(ctx.to_string())
    ))
    .map(|value| value["output"].clone())
}

fn locked(attrs: &Value) -> Result<Value, String> {
    resolve(
        &[
            ("gradle.lockfile", LOCKFILE),
            ("gradle/verification-metadata.xml", VERIFICATION),
            ("gradle/libs.versions.toml", CATALOG),
        ],
        attrs,
    )
}

fn target<'a>(resolved: &'a Value, name: &str) -> &'a Value {
    resolved["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| {
            target["name"] == name
                || (target["kind"] == "maven_artifact"
                    && format!(
                        "{}:{}:{}",
                        target["attrs"]["group"].as_str().unwrap(),
                        target["attrs"]["module"].as_str().unwrap(),
                        target["attrs"]["version"].as_str().unwrap()
                    ) == name)
        })
        .unwrap_or_else(|| panic!("no target `{name}` in {resolved:#}"))
}

#[test]
fn verification_policy_ambiguity_and_noncanonical_existing_pins_fail_closed() {
    let additions = json!({"g:lib:1": {"lib-1.jar": {"sha256": "a".repeat(64)}}});
    for (source, code) in [
        ("<verification-metadata><configuration><verify-metadata>false</verify-metadata><verify-metadata>true</verify-metadata></configuration><components/></verification-metadata>".to_owned(), "gradle_verification_metadata_invalid"),
        ("<verification-metadata><configuration><verify-signatures>false</verify-signatures><verify-signatures>true</verify-signatures></configuration><components/></verification-metadata>".to_owned(), "gradle_verification_metadata_invalid"),
        ("<verification-metadata><configuration><verify-metadata>false</verify-metadata></configuration><configuration><verify-metadata>true</verify-metadata></configuration><components/></verification-metadata>".to_owned(), "gradle_verification_metadata_invalid"),
        (format!("<verification-metadata><components><component group='g' name='lib' version='1'><artifact name='lib-1.jar'><sha256 value='{}'/></artifact></component></components></verification-metadata>", "A".repeat(64)), "gradle_checksum_policy_unsupported"),
    ] {
        for call in [
            format!("_gradle_verification_metadata({})", Value::from(source.clone())),
            format!("gradle_verification_metadata_encode({}, json_decode({}))", Value::from(source), Value::from(additions.to_string())),
        ] {
            let error = eval(&call).expect_err(&call);
            assert!(error.contains(code), "{error}");
        }
    }
}

#[test]
fn verification_updates_preserve_policy_and_require_explicit_nonconflicting_pins() {
    let previous = r#"<verification-metadata><configuration><verify-metadata>true</verify-metadata><verify-signatures>false</verify-signatures><trusted-artifacts><trust group="untouched" reason="reviewed &amp; approved"/></trusted-artifacts><ignored-keys><ignored-key id="0123456789ABCDEF" reason="revoked"/></ignored-keys></configuration><components><component group="g" name="old" version="1"><artifact name="old-1.jar"><sha256 value="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" origin="original"/></artifact></component></components></verification-metadata>"#;
    let additions = json!({"g:new:2": {"new-2.jar": {"sha256": "b".repeat(64)}}});
    let call = format!(
        "gradle_verification_metadata_encode({}, json_decode({}))",
        Value::from(previous),
        Value::from(additions.to_string())
    );
    let encoded = eval(&call).unwrap()["output"].as_str().unwrap().to_owned();
    assert!(encoded.contains("reason=\"reviewed &amp; approved\""));
    assert!(encoded.contains("ignored-key"));
    assert!(encoded.contains("origin=\"original\""));
    let parsed = eval(&format!(
        "_gradle_verification_metadata({})",
        Value::from(encoded.clone())
    ))
    .unwrap();
    assert_eq!(
        parsed["output"]["components"]["g:new"]["2"]["new-2.jar"]["sha256"],
        "b".repeat(64)
    );
    let noop = eval(&format!(
        "gradle_verification_metadata_encode({}, json_decode({}))",
        Value::from(encoded.clone()),
        Value::from(additions.to_string())
    ))
    .unwrap();
    assert_eq!(noop["output"], encoded);
    let conflict = json!({"g:old:1": {"old-1.jar": {"sha256": "c".repeat(64)}}});
    assert!(eval(&format!(
        "gradle_verification_metadata_encode({}, json_decode({}))",
        Value::from(previous),
        Value::from(conflict.to_string())
    ))
    .unwrap_err()
    .contains("gradle_verification_conflict"));
    let created = eval(&format!(
        "gradle_verification_metadata_encode(None, json_decode({}))",
        Value::from(additions.to_string())
    ))
    .unwrap();
    assert!(created["output"]
        .as_str()
        .unwrap()
        .contains("verify-metadata>true"));
}

#[test]
fn gradle_lock_state_becomes_one_fetch_target_per_module_and_one_classpath_per_configuration() {
    let resolved = locked(&json!({})).unwrap();
    let guava = target(&resolved, "com.google.guava:guava:33.7.2-jre");
    assert_eq!(guava["kind"], "maven_artifact");
    assert_eq!(guava["attrs"]["version"], "33.7.2-jre");
    assert_eq!(guava["attrs"]["file"], "guava-33.7.2-jre.jar");
    assert_eq!(
        guava["attrs"]["integrity"],
        json!({"sha256": "b530942257fb935f8b2cfaa5f8eb5bd59c555fd8e8d01b8ce98912e077ea606c"})
    );
    assert_eq!(
        guava["attrs"]["urls"],
        json!([
            "https://repo.maven.apache.org/maven2/com/google/guava/guava/33.7.2-jre/guava-33.7.2-jre.jar",
            "https://dl.google.com/dl/android/maven2/com/google/guava/guava/33.7.2-jre/guava-33.7.2-jre.jar",
        ])
    );
    // okio publishes Gradle module metadata that redirects the JVM variant to
    // okio-jvm, so the lock lists both and only okio-jvm has an archive.
    assert_eq!(
        target(&resolved, "com.squareup.okio:okio:3.18.2")["attrs"]["file"],
        ""
    );
    assert_eq!(
        target(&resolved, "com.squareup.okio:okio-jvm:3.18.2")["attrs"]["file"],
        "okio-jvm-3.18.2.jar"
    );
    // Parent POMs Gradle verified but did not lock are not fetched.
    assert!(resolved["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|target| target["attrs"]["module"].as_str())
        .all(|module| !module.contains("parent")));

    let compile = target(&resolved, "deps.configuration.compileClasspath");
    assert_eq!(compile["kind"], "gradle_classpath");
    let compile_deps = compile["deps"].as_array().unwrap();
    assert_eq!(compile_deps.len(), 10);
    let junit = json!(format!(
        "./{}",
        target(&resolved, "junit:junit:4.13.2")["name"]
            .as_str()
            .unwrap()
    ));
    assert!(!compile_deps.contains(&junit));
    assert!(
        target(&resolved, "deps.configuration.testRuntimeClasspath")["deps"]
            .as_array()
            .unwrap()
            .contains(&junit)
    );
    assert_eq!(
        target(&resolved, "deps.configuration.annotationProcessor")["deps"],
        json!([])
    );
    assert_eq!(
        compile["attrs"]["_affected_srcs"],
        json!(["gradle.lockfile", "gradle/verification-metadata.xml"])
    );
    assert_eq!(
        resolved["roots"],
        json!([
            "deps.configuration.annotationProcessor",
            "deps.configuration.compileClasspath",
            "deps.configuration.runtimeClasspath",
            "deps.configuration.testAnnotationProcessor",
            "deps.configuration.testCompileClasspath",
            "deps.configuration.testRuntimeClasspath",
        ])
    );
}

#[test]
#[ignore = "requires Gradle; set STRUO_TEST_GRADLE to its executable"]
fn native_gradle_accepts_written_verification_and_rejects_changed_artifact_bytes() {
    use sha2::{Digest, Sha256};
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let repository = root.join("repo/g/lib/1");
    std::fs::create_dir_all(&repository).unwrap();
    let pom = "<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>lib</artifactId><version>1</version></project>";
    let jar = b"native verified artifact";
    std::fs::write(repository.join("lib-1.pom"), pom).unwrap();
    std::fs::write(repository.join("lib-1.jar"), jar).unwrap();
    let additions = json!({"g:lib:1": {"lib-1.pom": {"sha256": hex::encode(Sha256::digest(pom.as_bytes()))}, "lib-1.jar": {"sha256": hex::encode(Sha256::digest(jar))}}});
    let encoded = eval(&format!(
        "gradle_verification_metadata_encode(None, json_decode({}))",
        Value::from(additions.to_string())
    ))
    .unwrap()["output"]
        .as_str()
        .unwrap()
        .to_owned();
    std::fs::create_dir(root.join("gradle")).unwrap();
    std::fs::write(root.join("gradle/verification-metadata.xml"), &encoded).unwrap();
    std::fs::write(
        root.join("settings.gradle"),
        "rootProject.name = 'verification'\n",
    )
    .unwrap();
    std::fs::write(root.join("build.gradle"), "plugins { id 'java-library' }\nrepositories { maven { url = uri('repo') } }\ndependencies { implementation 'g:lib:1' }\ntasks.register('verify') { doLast { assert configurations.compileClasspath.files*.name == ['lib-1.jar'] } }\n").unwrap();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap_or_else(|_| "gradle".into());
    for valid in [true, false] {
        if !valid {
            std::fs::write(repository.join("lib-1.jar"), b"changed artifact").unwrap();
        }
        let output = std::process::Command::new(&gradle)
            .current_dir(root)
            .env(
                "GRADLE_USER_HOME",
                root.join(if valid { "valid-home" } else { "invalid-home" }),
            )
            .args([
                "--offline",
                "--no-daemon",
                "--console=plain",
                "--dependency-verification",
                "strict",
                "verify",
            ])
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            valid,
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if !valid {
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("Dependency verification failed")
            );
        }
        assert_eq!(
            std::fs::read_to_string(root.join("gradle/verification-metadata.xml")).unwrap(),
            encoded
        );
    }
}

#[test]
fn selected_configurations_emit_only_their_modules() {
    let resolved = locked(&json!({"configurations": ["compileClasspath"]})).unwrap();
    let names = resolved["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|target| target["attrs"]["module"].as_str())
        .collect::<Vec<_>>();
    assert!(!names.contains(&"junit"));
    assert!(!names.contains(&"hamcrest-core"));
    assert_eq!(
        resolved["roots"],
        json!(["deps.configuration.compileClasspath"])
    );

    let error = locked(&json!({"configurations": ["releaseRuntimeClasspath"]})).unwrap_err();
    assert!(error.contains("gradle_configuration_unlocked"), "{error}");
}

#[test]
fn configurations_can_lock_different_versions_of_the_same_module() {
    let resolved = resolve(
        &[
            ("gradle.lockfile", "a:lib:1.0=compileClasspath\na:lib:2.0=testRuntimeClasspath\nempty=\n"),
            ("gradle/verification-metadata.xml", r#"<verification-metadata><components>
<component group="a" name="lib" version="1.0"><artifact name="lib-1.0.jar"><sha256 value="aaaa"/></artifact></component>
<component group="a" name="lib" version="2.0"><artifact name="lib-2.0.jar"><sha256 value="bbbb"/></artifact></component>
</components></verification-metadata>"#),
        ],
        &json!({}),
    ).unwrap();
    let compile = &target(&resolved, "deps.configuration.compileClasspath")["deps"][0];
    let runtime = &target(&resolved, "deps.configuration.testRuntimeClasspath")["deps"][0];
    assert_ne!(compile, runtime);
    assert_eq!(
        target(
            &resolved,
            compile.as_str().unwrap().trim_start_matches("./")
        )["attrs"]["version"],
        "1.0"
    );
    assert_eq!(
        target(
            &resolved,
            runtime.as_str().unwrap().trim_start_matches("./")
        )["attrs"]["version"],
        "2.0"
    );
}

#[test]
fn changing_one_lock_entry_changes_only_that_module() {
    let before = locked(&json!({})).unwrap();
    let bumped_lock = LOCKFILE.replace("junit:junit:4.13.2", "junit:junit:4.13.1");
    let bumped_verification = VERIFICATION
        .replace("version=\"4.13.2\"", "version=\"4.13.1\"")
        .replace("junit-4.13.2.jar", "junit-4.13.1.jar")
        .replace(
            "8e495b634469d64fb8acfa3495a065cbacc8a0fff55ce1e31007be4c16dc57d3",
            "c30719db974d6452793fe191b3638a5777005485bae145924044530ffa5f6122",
        );
    let after = resolve(
        &[
            ("gradle.lockfile", &bumped_lock),
            ("gradle/verification-metadata.xml", &bumped_verification),
        ],
        &json!({}),
    )
    .unwrap();
    for old in before["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|target| target["kind"] == "maven_artifact" && target["attrs"]["module"] != "junit")
    {
        assert_eq!(target(&after, old["name"].as_str().unwrap()), old);
    }
    assert_ne!(
        target(&before, "junit:junit:4.13.2")["attrs"]["integrity"],
        target(&after, "junit:junit:4.13.1")["attrs"]["integrity"]
    );
    assert_eq!(
        target(&before, "deps.configuration.compileClasspath"),
        target(&after, "deps.configuration.compileClasspath")
    );
}

#[test]
fn stale_or_missing_lock_state_fails_with_the_gradle_command_that_repairs_it() {
    let unverified = LOCKFILE.replace(
        "junit:junit:4.13.2=",
        "junit:junit:4.13.2=\ncom.example:added:1.0=",
    );
    let error = resolve(
        &[
            ("gradle.lockfile", &unverified),
            ("gradle/verification-metadata.xml", VERIFICATION),
        ],
        &json!({}),
    )
    .unwrap_err();
    assert!(
        error.contains("gradle_verification_metadata_stale"),
        "{error}"
    );
    assert!(error.contains("com.example:added:1.0"), "{error}");
    assert!(
        error.contains("--write-locks --write-verification-metadata sha256"),
        "{error}"
    );

    let error = resolve(&[("gradle.lockfile", LOCKFILE)], &json!({})).unwrap_err();
    assert!(
        error.contains("gradle_verification_metadata_missing"),
        "{error}"
    );
    let error = resolve(
        &[("gradle/verification-metadata.xml", VERIFICATION)],
        &json!({}),
    )
    .unwrap_err();
    assert!(error.contains("gradle_lockfile_missing"), "{error}");

    // Catalog entries impose no constraints until the build uses them.
    let strict = format!(
        "{CATALOG}\n[libraries.strict-junit]\nmodule = \"junit:junit\"\nversion = {{ strictly = \"4.13.1\" }}\n"
    );
    let files = [
        ("gradle.lockfile", LOCKFILE),
        ("gradle/verification-metadata.xml", VERIFICATION),
        ("gradle/libs.versions.toml", &strict),
    ];
    resolve(&files, &json!({})).unwrap();
    let error = resolve(&files, &json!({"libraries": ["strict-junit"]})).unwrap_err();
    assert!(error.contains("gradle_lockfile_stale"), "{error}");
    // A plain requirement may be upgraded by conflict resolution.
    let required = format!(
        "{CATALOG}\n[libraries.old-junit]\nmodule = \"junit:junit\"\nversion = \"4.12\"\n[libraries.range]\nmodule = \"junit:junit\"\nversion = {{ strictly = \"[4.0, 5.0[\" }}\n"
    );
    resolve(
        &[
            ("gradle.lockfile", LOCKFILE),
            ("gradle/verification-metadata.xml", VERIFICATION),
            ("gradle/libs.versions.toml", &required),
        ],
        &json!({}),
    )
    .unwrap();
}

#[test]
fn verification_metadata_is_read_the_way_gradle_writes_it() {
    let lock = "a.b:lib:1.0=runtimeClasspath\na.b:native:2.0=runtimeClasspath\nempty=\n";
    let verification = r#"<?xml version="1.0" encoding="UTF-8"?>
<verification-metadata>
   <configuration>
      <trusted-artifacts>
         <trust group="a.b" name="lib"/>
      </trusted-artifacts>
   </configuration>
   <components>
      <!-- <component group="a.b" name="lib" version="1.0"> -->
      <component group='a.b'
                 name="lib" version="1.0">
         <artifact name="lib-1.0.jar">
            <sha256 value="aaaa" origin="Generated by Gradle"/>
         </artifact>
         <artifact name="lib-1.0-sources.jar">
            <sha256 value="dddd"/>
         </artifact>
      </component>
      <component group="a.b" name="native" version="2.0">
         <artifact name="native-2.0-linux.jar"><sha1 value="eeee"/></artifact>
         <artifact name="native-2.0-macos.jar"><sha1 value="ffff"/></artifact>
      </component>
   </components>
</verification-metadata>
"#;
    let files = [
        ("gradle.lockfile", lock),
        ("gradle/verification-metadata.xml", verification),
    ];
    let error = resolve(&files, &json!({})).unwrap_err();
    assert!(error.contains("gradle_artifact_ambiguous"), "{error}");
    assert!(error.contains("native-2.0-linux.jar"), "{error}");

    let resolved = resolve(
        &files,
        &json!({"artifacts": {"a.b:native": "native-2.0-linux.jar"}, "repositories": ["https://mirror.example/maven/"]}),
    )
    .unwrap();
    let lib = target(&resolved, "a.b:lib:1.0");
    assert_eq!(lib["attrs"]["file"], "lib-1.0.jar");
    assert_eq!(lib["attrs"]["integrity"], json!({"sha256": "aaaa"}));
    let native = target(&resolved, "a.b:native:2.0");
    assert_eq!(native["attrs"]["integrity"], json!({"sha1": "eeee"}));
    assert_eq!(
        native["attrs"]["urls"],
        json!(["https://mirror.example/maven/a/b/native/2.0/native-2.0-linux.jar"])
    );
}

#[test]
fn each_module_declares_one_fetch_and_classpaths_expose_their_jars() {
    let module = |file: &str| {
        let ctx = json!({
            "label": {"package": "", "name": "deps.a.b.lib", "id": "deps.a.b.lib"},
            "attr": {"group": "a.b", "module": "lib", "version": "1.0", "file": file, "integrity": {"sha256": "aa"}, "urls": ["https://m/1", "https://m/2"]},
            "deps": [],
        });
        eval(&format!(
            "_maven_artifact_impl(json_decode({}))",
            Value::from(ctx.to_string())
        ))
        .unwrap()
    };
    let jar = module("lib-1.0.jar");
    assert_eq!(
        jar["downloads"],
        json!([{"urls": ["https://m/1", "https://m/2"], "destination": jar["output"]["compile_jar"], "integrity": {"sha256": "aa"}, "extract": null, "identifier": "maven_artifact:a.b:lib:1.0"}])
    );
    assert!(jar["output"]["compile_jar"]
        .as_str()
        .unwrap()
        .ends_with("lib-1.0.jar"));

    let redirect = module("");
    assert_eq!(redirect["downloads"], json!([]));
    assert_eq!(redirect["output"].get("compile_jar"), None);

    let ctx = json!({
        "label": {"package": "", "name": "deps.compileClasspath", "id": "deps.compileClasspath"},
        "attr": {"configuration": "compileClasspath"},
        "deps": [{"compile_jar": "x.jar"}, {}, {"compile_jar": "y.jar"}, {"compile_jar": "x.jar"}],
    });
    let classpath = eval(&format!(
        "_gradle_classpath_impl(json_decode({}))",
        Value::from(ctx.to_string())
    ))
    .unwrap();
    assert_eq!(
        classpath["output"]["transitive_compile_jars"],
        json!(["x.jar", "y.jar"])
    );
    assert_eq!(
        classpath["output"]["transitive_runtime_jars"],
        json!(["x.jar", "y.jar"])
    );
}

#[test]
fn maven_fetch_declarations_are_checkout_independent() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let mut declarations = Vec::new();
    for workspace in [first.path(), second.path()] {
        let resolved = locked(&json!({"configurations": ["compileClasspath"]})).unwrap();
        let artifact = target(&resolved, "com.google.guava:guava:33.7.2-jre");
        let id = format!("lib/{}", artifact["name"].as_str().unwrap());
        let build_dir = format!(".struo/out/{id}");
        let ctx = json!({
            "label": {"package": "lib", "name": artifact["name"], "id": id},
            "attr": artifact["attrs"],
            "deps": [],
        });
        let store = AnalysisStore::new(
            workspace.to_path_buf(),
            "lib".to_string(),
            build_dir.clone(),
        );
        let (_, declaration) = with_active_store(store, || {
            eval(&format!(
                "_maven_artifact_impl(json_decode({}))",
                Value::from(ctx.to_string())
            ))
        });
        let declaration = declaration.unwrap();
        assert!(!declaration
            .to_string()
            .contains(workspace.to_str().unwrap()));
        assert_eq!(
            declaration["downloads"][0]["destination"],
            format!("{build_dir}/guava-33.7.2-jre.jar")
        );
        assert_eq!(
            declaration["downloads"][0]["integrity"],
            json!({"sha256": "b530942257fb935f8b2cfaa5f8eb5bd59c555fd8e8d01b8ce98912e077ea606c"})
        );
        declarations.push(declaration);
    }
    assert_eq!(declarations[0], declarations[1]);
}

#[test]
fn ambiguous_artifacts_and_unsupported_checksum_policies_are_not_guessed() {
    let lock = "g:lib:1.0=compileClasspath\nempty=\n";
    for (artifacts, code) in [
        (
            r#"<artifact name="lib-1.0.jar"><sha256 value="aaaa"/></artifact><artifact name="lib-1.0-linux.jar"><sha256 value="bbbb"/></artifact>"#,
            "gradle_artifact_ambiguous",
        ),
        (
            r#"<artifact name="lib-1.0.jar"><sha256 value="aaaa"><also-trust value="bbbb"/></sha256></artifact>"#,
            "gradle_checksum_policy_unsupported",
        ),
        (
            r#"<artifact name="lib-1.0.jar"><sha256 value="aaaa"/><sha512 value="bbbb"/></artifact>"#,
            "gradle_checksum_policy_unsupported",
        ),
        (
            r#"<artifact name="renamed.jar"><sha256 value="aaaa"/></artifact>"#,
            "gradle_artifact_url_unknown",
        ),
    ] {
        let verification = format!(
            r#"<verification-metadata><components><component group="g" name="lib" version="1.0">{artifacts}</component></components></verification-metadata>"#
        );
        let error = resolve(
            &[
                ("gradle.lockfile", lock),
                ("gradle/verification-metadata.xml", &verification),
            ],
            &json!({}),
        )
        .unwrap_err();
        assert!(error.contains(code), "expected {code}: {error}");
    }
    let verification = r#"<verification-metadata><components><component group="g" name="lib" version="1.0"><artifact name="renamed.jar"><sha256 value="aaaa"/></artifact></component></components></verification-metadata>"#;
    let resolved = resolve(&[("gradle.lockfile", lock), ("gradle/verification-metadata.xml", verification)], &json!({"artifact_urls": {"g:lib:1.0/renamed.jar": ["https://repo.example/g/lib/1.0/lib-1.0.jar"]}})).unwrap();
    assert_eq!(
        target(&resolved, "g:lib:1.0")["attrs"]["urls"],
        json!(["https://repo.example/g/lib/1.0/lib-1.0.jar"])
    );
}

#[test]
fn unrelated_lock_versions_do_not_rename_selected_targets_or_reject_selected_aliases() {
    let verification = r#"<verification-metadata><components><component group="g" name="lib" version="1.0"><artifact name="lib-1.0.jar"><sha256 value="aaaa"/></artifact></component></components></verification-metadata>"#;
    let catalog = "[libraries]\nlib = { module = 'g:lib', version = { strictly = '1.0' } }\n";
    let attrs = json!({"configurations": ["compileClasspath"], "libraries": ["lib"]});
    let resolve_lock = |lock| {
        resolve(
            &[
                ("gradle.lockfile", lock),
                ("gradle/verification-metadata.xml", verification),
                ("gradle/libs.versions.toml", catalog),
            ],
            &attrs,
        )
        .unwrap()
    };
    let before = resolve_lock("g:lib:1.0=compileClasspath\nempty=\n");
    let after = resolve_lock("g:lib:1.0=compileClasspath\ng:lib:2.0=otherClasspath\nempty=\n");
    assert_eq!(before, after);
    for module in before["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|target| target["kind"] == "maven_artifact")
    {
        assert_eq!(
            module["attrs"]["_affected_srcs"],
            json!([
                "gradle.lockfile",
                "gradle/verification-metadata.xml",
                "gradle/libs.versions.toml"
            ])
        );
    }
}

#[test]
fn native_coordinate_boundaries_do_not_collide_with_each_other_or_configurations() {
    let verification = r#"<verification-metadata><components>
<component group="a" name="b.c" version="1"><artifact name="b.c-1.jar"><sha256 value="aaaa"/></artifact></component>
<component group="a.b" name="c" version="1"><artifact name="c-1.jar"><sha256 value="bbbb"/></artifact></component>
</components></verification-metadata>"#;
    let resolved = resolve(
        &[
            ("gradle.lockfile", "a:b.c:1=a.b.c\na.b:c:1=a.b.c\nempty=\n"),
            ("gradle/verification-metadata.xml", verification),
        ],
        &json!({}),
    )
    .unwrap();
    let names = resolved["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|target| target["name"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(names.len(), 3);
    assert_ne!(
        target(&resolved, "a:b.c:1")["name"],
        target(&resolved, "a.b:c:1")["name"]
    );
    assert_eq!(
        target(&resolved, "deps.configuration.a.b.c")["deps"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn unsupported_native_verification_and_artifact_selections_fail_closed() {
    let lock = "g:lib:1.0=compileClasspath\n";
    for (configuration, artifacts, code) in [
        (
            "",
            r#"<artifact name="lib-1.0.jar"><sha256 value="aaaa"/><md5 value="bbbb"/></artifact>"#,
            "gradle_checksum_policy_unsupported",
        ),
        (
            "<configuration><verify-signatures>true</verify-signatures></configuration>",
            r#"<artifact name="lib-1.0.jar"><sha256 value="aaaa"/></artifact>"#,
            "gradle_checksum_policy_unsupported",
        ),
        (
            "",
            r#"<artifact name="lib-1.0.pom"><sha256 value="aaaa"/></artifact>"#,
            "gradle_artifact_selection_required",
        ),
    ] {
        let verification = format!(
            r#"<verification-metadata>{configuration}<components><component group="g" name="lib" version="1.0">{artifacts}</component></components></verification-metadata>"#
        );
        let error = resolve(
            &[
                ("gradle.lockfile", lock),
                ("gradle/verification-metadata.xml", &verification),
            ],
            &json!({}),
        )
        .unwrap_err();
        assert!(error.contains(code), "expected {code}: {error}");
    }
    let verification = r#"<verification-metadata><components><component group="g" name="lib" version="1.0"><artifact name="lib-1.0.pom"><sha256 value="aaaa"/></artifact></component></components></verification-metadata>"#;
    let resolved = resolve(
        &[
            ("gradle.lockfile", lock),
            ("gradle/verification-metadata.xml", verification),
        ],
        &json!({"artifacts": {"g:lib": ""}}),
    )
    .unwrap();
    assert_eq!(target(&resolved, "g:lib:1.0")["attrs"]["file"], "");
}

#[test]
fn native_lock_updates_replace_only_selected_configurations() {
    let previous =
        "# previous\ng:shared:1=compile,runtime\ng:old:7=compile\ng:test:3=test\nempty=unused\n";
    let call = format!(
        "gradle_lockfile_encode({}, {{\"compile\": [\"g:shared:2\", \"g:new:4\", \"g:new:4\"], \"test\": None, \"newEmpty\": []}})",
        Value::from(previous)
    );
    let encoded = eval(&call).unwrap()["output"].as_str().unwrap().to_owned();
    assert_eq!(
        encoded,
        "# This is a Gradle generated file for dependency locking.\n# Manual edits can break the build and are not advised.\n# This file is expected to be part of source control.\ng:new:4=compile\ng:shared:1=runtime\ng:shared:2=compile\nempty=newEmpty,unused\n"
    );
    let roundtrip = eval(&format!(
        "gradle_lockfile_encode({}, {{}})",
        Value::from(encoded.clone())
    ))
    .unwrap();
    assert_eq!(roundtrip["output"], encoded);
}

#[test]
fn native_lock_creation_empty_configuration_and_deletion_are_distinct() {
    let created =
        eval("gradle_lockfile_encode(None, {\"compile\": [\"g:b:2\", \"g:a:1\"]})").unwrap();
    assert!(created["output"]
        .as_str()
        .unwrap()
        .ends_with("g:a:1=compile\ng:b:2=compile\nempty=\n"));
    let empty = eval("gradle_lockfile_encode(None, {\"compile\": []})").unwrap();
    assert!(empty["output"]
        .as_str()
        .unwrap()
        .ends_with("empty=compile\n"));
    let deleted =
        eval("gradle_lockfile_encode(\"g:a:1=compile\\nempty=\\n\", {\"compile\": None})").unwrap();
    assert_eq!(deleted["output"], Value::Null);
    assert_eq!(
        eval("gradle_lockfile_encode(None, {})").unwrap()["output"],
        Value::Null
    );
}

#[test]
fn native_lock_writer_rejects_unsettled_versions_and_delimiter_injection() {
    for updates in [
        json!({"compile": ["g:a:1", "g:a:2"]}),
        json!({"compile,other": ["g:a:1"]}),
        json!({"compile": ["g:a:1\nempty=test"]}),
        json!({"compile": ["g:a"]}),
    ] {
        let error = eval(&format!(
            "gradle_lockfile_encode(None, json_decode({}))",
            Value::from(updates.to_string())
        ))
        .unwrap_err();
        assert!(error.contains("gradle_lock_state_invalid"), "{error}");
    }
}

#[test]
fn gradle_lock_helpers_load_through_production_schema_discovery() {
    struo_frontend::built_in_target_kind_schemas_result().unwrap();
    assert!(struo_frontend::built_in_target_kind_schema("gradle_dependencies").is_some());
}

#[test]
fn gradle_classpaths_are_accepted_by_builtin_android_consumers() {
    for consumer in ["android_library", "android_binary"] {
        let schema = struo_frontend::built_in_target_kind_schema(consumer).unwrap();
        let deps = schema.deps.iter().find(|dep| dep.name == "deps").unwrap();
        for producer in ["maven_artifact", "gradle_classpath"] {
            let schema = struo_frontend::built_in_target_kind_schema(producer).unwrap();
            assert!(
                schema
                    .providers
                    .iter()
                    .any(|provider| deps.expected_providers.contains(provider)),
                "{consumer} rejects {producer}"
            );
        }
    }
}

#[test]
fn native_lock_updates_validate_previous_state_without_losing_rows() {
    for previous in [
        "g:a:1=compile=other\n",
        "g:a:1=\n",
        "g:a:1=compile\ng:a:2=compile\nempty=\n",
    ] {
        let error = eval(&format!(
            "gradle_lockfile_encode({}, {{}})",
            Value::from(previous)
        ))
        .unwrap_err();
        assert!(error.contains("gradle_lock_state_invalid"), "{error}");
    }
    let repaired = eval("gradle_lockfile_encode(\"g:a:1=compile\\ng:a:2=compile\\nempty=\\n\", {\"compile\": [\"g:a:3\"]})").unwrap();
    assert!(repaired["output"]
        .as_str()
        .unwrap()
        .ends_with("g:a:3=compile\nempty=\n"));
    let deleted = eval("gradle_lockfile_encode(\"g:a:1=compile\\ng:a:2=compile\\nempty=\\n\", {\"compile\": None})").unwrap();
    assert_eq!(deleted["output"], Value::Null);
    let cr =
        eval("gradle_lockfile_encode(\"g:a:1=compile\\rg:b:2=runtime\\rempty=\\r\", {})").unwrap();
    assert!(cr["output"]
        .as_str()
        .unwrap()
        .ends_with("g:a:1=compile\ng:b:2=runtime\nempty=\n"));
    let literal = eval("gradle_lockfile_encode(\"g:a:1= compile\\nempty=\\n\", {})").unwrap();
    assert!(literal["output"]
        .as_str()
        .unwrap()
        .ends_with("g:a:1= compile\nempty=\n"));
    let trailing =
        eval("gradle_lockfile_encode(\"g:a:1=compile,,\\nempty=unused,,\\n\", {})").unwrap();
    assert!(trailing["output"]
        .as_str()
        .unwrap()
        .ends_with("g:a:1=compile\nempty=unused\n"));
    let removed =
        eval("gradle_lockfile_encode(\"g:a:1=compile,\\nempty=\\n\", {\"compile\": None})")
            .unwrap();
    assert_eq!(removed["output"], Value::Null);
}

#[test]
#[ignore = "requires Gradle; set STRUO_TEST_GRADLE to its executable"]
fn native_gradle_accepts_encoded_partial_updates_in_strict_mode() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    for version in ["1", "2"] {
        let directory = root.join(format!("repo/g/shared/{version}"));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join(format!("shared-{version}.pom")),
            format!("<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>shared</artifactId><version>{version}</version></project>"),
        )
        .unwrap();
        std::fs::write(directory.join(format!("shared-{version}.jar")), []).unwrap();
    }
    std::fs::write(
        root.join("settings.gradle"),
        "rootProject.name = 'lock-writer'\n",
    )
    .unwrap();
    std::fs::write(
        root.join("build.gradle"),
        r"
repositories { maven { url = uri('repo') } }
configurations { compile; runtime; newEmpty; unused }
dependencyLocking { lockAllConfigurations(); lockMode = LockMode.STRICT }
dependencies { compile 'g:shared:2'; runtime 'g:shared:1' }
tasks.register('verify') {
    doLast {
        assert configurations.compile.files*.name == ['shared-2.jar']
        assert configurations.runtime.files*.name == ['shared-1.jar']
        assert configurations.newEmpty.files.empty
        assert configurations.unused.files.empty
    }
}
",
    )
    .unwrap();
    let encoded = eval("gradle_lockfile_encode(\"g:shared:1=compile,runtime\\nempty=unused\\n\", {\"compile\": [\"g:shared:2\"], \"newEmpty\": []})")
        .unwrap()["output"]
        .as_str()
        .unwrap()
        .to_owned();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap_or_else(|_| "gradle".to_owned());
    for (write_locks, valid) in [(false, false), (false, true), (true, true)] {
        let proposed = if valid {
            encoded.clone()
        } else {
            encoded.replace("g:shared:2=compile", "g:shared:1=compile")
        };
        std::fs::write(root.join("gradle.lockfile"), &proposed).unwrap();
        let mut command = std::process::Command::new(&gradle);
        command
            .current_dir(root)
            .env("GRADLE_USER_HOME", root.join("gradle-home"))
            .args(["--offline", "--no-daemon", "--console=plain", "verify"]);
        if write_locks {
            command.arg("--write-locks");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success() == valid,
            "Gradle write_locks={write_locks}, valid={valid}:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if !valid {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("Dependency version enforced by Dependency Locking"),
                "{stderr}"
            );
            continue;
        }
        assert_eq!(
            std::fs::read_to_string(root.join("gradle.lockfile")).unwrap(),
            encoded
        );
    }
}
