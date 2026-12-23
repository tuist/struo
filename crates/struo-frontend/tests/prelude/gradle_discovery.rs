use serde_json::{json, Value};
use struo_frontend::analysis::{with_active_store, AnalysisStore};

fn declarations(files: &Value, configurations: &[&str]) -> Result<Value, String> {
    super::gradle_dependencies::eval(&format!(
        "_gradle_owned_declarations(json_decode({}), json_decode({}), project = True)",
        Value::from(files.to_string()),
        Value::from(json!(configurations).to_string())
    ))
    .map(|value| value["output"].clone())
}

#[test]
fn gradle_owned_document_retains_plugin_expressions_in_shared_program() {
    let files = json!({"build.gradle.kts": "plugins { id(\"com.android.library\") version \"8.10.1\" }\nandroid { flavorDimensions += listOf(\"tier\", \"channel\")\nproductFlavors { create(\"free\") { dimension = \"tier\" } } }"});
    let document = super::gradle_dependencies::eval(&format!(
        "_gradle_owned_document(json_decode({}))",
        Value::from(files.to_string())
    ))
    .unwrap()["output"]
        .clone();
    assert_eq!(document["plugins"][0]["id"], "com.android.library");
    let android = &document["program"][1];
    assert_eq!(android["tokens"][0]["text"], "android");
    let expression = &android["body"][0]["tokens"];
    assert_eq!(expression[0]["text"], "flavorDimensions");
    assert_eq!(expression[1]["text"], "+=");
    assert_eq!(expression[4]["text"], "tier");
    assert_eq!(expression[6]["text"], "channel");
    let error = declarations(&files, &["compileClasspath"]).unwrap_err();
    assert!(error.contains("gradle_dsl_unsupported"), "{error}");
    assert!(!error.contains("Unsupported token"), "{error}");
}

#[test]
fn gradle_owned_groovy_and_kotlin_declarations_preserve_classpath_boundaries() {
    for (script, source) in [
        (
            "build.gradle",
            include_str!("../../../../fixtures/gradle_owned/groovy/build.gradle"),
        ),
        (
            "build.gradle.kts",
            include_str!("../../../../fixtures/gradle_owned/kotlin/build.gradle.kts"),
        ),
    ] {
        let model = declarations(&json!({script: source, "settings.gradle": "rootProject.name = 'owned'", "src/main/java/Main.java": "class Main {}", "src/test/java/Test.java": "class Test {}"}), &["compileClasspath", "runtimeClasspath", "testCompileClasspath", "testRuntimeClasspath"]).unwrap();
        for (configuration, modules) in [
            (
                "compileClasspath",
                vec!["compile", "compile-api", "internal", "public"],
            ),
            ("runtimeClasspath", vec!["runtime", "internal", "public"]),
            (
                "testCompileClasspath",
                vec!["test-compile", "compile-api", "test", "internal", "public"],
            ),
            (
                "testRuntimeClasspath",
                vec!["test-runtime", "runtime", "test", "internal", "public"],
            ),
        ] {
            assert_eq!(
                model["requirements"][configuration]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|dep| dep["module"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                modules,
                "{script}: {configuration}"
            );
        }
        assert_eq!(
            model["compilation"]["sources"],
            json!(["src/main/java/Main.java"])
        );
        let expected = if script == "build.gradle.kts" {
            json!([
                "-source",
                "17",
                "-target",
                "17",
                "-encoding",
                "UTF-8",
                "-g",
                "-proc:none"
            ])
        } else {
            json!(["--release", "11", "-encoding", "UTF-8", "-g", "-proc:none"])
        };
        assert_eq!(model["compilation"]["compiler_args"], expected);
        assert_eq!(
            model["configuration_attributes"]["compileClasspath"]["org.gradle.jvm.version"],
            if script == "build.gradle.kts" { 17 } else { 11 }
        );
        assert_eq!(
            model["configuration_attributes"]["runtimeClasspath"]["org.gradle.jvm.version"],
            if script == "build.gradle.kts" { 17 } else { 11 }
        );
    }
}

#[test]
fn gradle_owned_java_compiler_configuration_uses_evaluated_values() {
    for (script, source, expected, jvm) in [
        ("build.gradle", "java { toolchain { languageVersion = JavaLanguageVersion.of(17) } }", json!(["-source","17","-target","17","-encoding","UTF-8","-g","-proc:none"]), 17),
        ("build.gradle", "tasks.named('compileJava') { options.debug = false; options.encoding = 'UTF-16'; options.warnings = false; options.deprecation = true; options.verbose = true }", json!(["-source","17","-target","17","-encoding","UTF-16","-g:none","-proc:none","-deprecation","-nowarn","-verbose"]), 17),
        ("build.gradle", "sourceCompatibility = '11'; targetCompatibility = '12'", json!(["-source","11","-target","12","-encoding","UTF-8","-g","-proc:none"]), 12),
        ("build.gradle", "def selected = 11\ntasks.named('compileJava') { options.release = selected }\nselected = 12", json!(["--release","12","-encoding","UTF-8","-g","-proc:none"]), 12),
        ("build.gradle", "def selected = 12\nif (JavaVersion.VERSION_11 == 11) { selected = 11 }\ntasks.named('compileJava') { options.release = selected }", json!(["--release","12","-encoding","UTF-8","-g","-proc:none"]), 12),
        ("build.gradle", "java { sourceCompatibility = JavaVersion.VERSION_1_8; targetCompatibility = sourceCompatibility }\ndef selected = 12\nif (sourceCompatibility == 8) { selected = 9 }\nif (sourceCompatibility != JavaVersion.VERSION_1_8) { selected = 7 }\nif (JavaVersion.VERSION_11 == JavaVersion.VERSION_12) { selected = 6 }\ntasks.named('compileJava') { options.release = selected }", json!(["--release","12","-encoding","UTF-8","-g","-proc:none"]), 12),
        ("build.gradle.kts", "val selected = 9 + 2\njava { sourceCompatibility = JavaVersion.VERSION_11; targetCompatibility = JavaVersion.VERSION_12; toolchain { languageVersion = JavaLanguageVersion.of(17) } }\ntasks.compileJava { if (selected == 11) { options.release.set(selected) } else { options.release.set(17) } }", json!(["--release","11","-encoding","UTF-8","-g","-proc:none"]), 11),
    ] {
        let plugin = if script == "build.gradle.kts" { "plugins { java }" } else { "plugins { id 'java' }" };
        let model = declarations(&json!({script:format!("{plugin}\n{source}")}), &["compileClasspath", "runtimeClasspath"]).unwrap();
        assert_eq!(model["compilation"]["compiler_args"], expected, "{script}: {source}");
        for configuration in ["compileClasspath", "runtimeClasspath"] {
            assert_eq!(model["configuration_attributes"][configuration]["org.gradle.jvm.version"], jvm, "{script}: {source}");
        }
    }
    let error = declarations(&json!({"build.gradle.kts":"plugins { java }\ntasks.named(\"compileJava\") { options.release.set(11) }"}), &["compileClasspath"]).unwrap_err();
    assert!(error.contains("declared JavaCompile type"), "{error}");
    for source in [
        "def version = \"${JavaVersion.VERSION_1_8}\"",
        "def version = JavaVersion.VERSION_11 + 1",
        "def version = JavaVersion.VERSION_11 < JavaVersion.VERSION_12",
        "sourceCompatibility = JavaVersion.VERSION_8",
    ] {
        let error = declarations(
            &json!({"build.gradle":format!("plugins {{ id 'java' }}\n{source}")}),
            &["compileClasspath"],
        )
        .unwrap_err();
        assert!(
            error.contains("gradle_dsl_unsupported"),
            "{source}: {error}"
        );
    }
}

fn java_dependency_value_files(script: &str) -> Value {
    let (plugin, declaration) = if script == "build.gradle.kts" {
        ("`java-library`", "val selected = \"2\"")
    } else {
        ("id 'java-library'", "def selected = '2'")
    };
    let exclusion = if script == "build.gradle.kts" {
        "exclude(group = \"excluded\", module = \"child\"); exclude(group = \"excluded\", module = \"child\"); if (false) { exclude(group = \"wrong\") }"
    } else {
        "exclude group: 'excluded', module: 'child'; exclude(group: 'excluded', module: 'child'); if (false) { exclude group: 'wrong' }"
    };
    let group_only = if script == "build.gradle.kts" {
        "exclude(group = \"whole-group\")"
    } else {
        "exclude group: 'whole-group'"
    };
    let module_only = if script == "build.gradle.kts" {
        "exclude(module = \"whole-module\")"
    } else {
        "exclude module: 'whole-module'"
    };
    let source = format!(
        r#"plugins {{ {plugin} }}
{declaration}
if (true) {{ dependencies {{ implementation("g:direct:$selected") {{ {exclusion} }} }} }}
if (false) {{ dependencies {{ implementation("g:wrong:1") }} }}
dependencies {{
    implementation(libs.example.core) {{ {group_only}; {module_only} }}
    constraints {{
        implementation("g:direct:1") {{ version {{ strictly("3"); reject("0"); require(selected); prefer("4"); reject("1", "5"); reject("6") }} }}
        runtimeOnly("g:runtime") {{ version {{ prefer("7") }} }}
    }}
}}
"#
    );
    json!({script: source, "settings.gradle":"rootProject.name='rich-dependencies'", "gradle/libs.versions.toml": "[versions]\nrelease='1.2'\n[libraries]\nexample-core={module='g:catalog',version.ref='release'}"})
}

#[test]
fn gradle_owned_java_dependencies_evaluate_values_catalogs_and_rich_constraints() {
    for script in ["build.gradle", "build.gradle.kts"] {
        let model = declarations(
            &java_dependency_value_files(script),
            &["compileClasspath", "runtimeClasspath"],
        )
        .unwrap();
        let direct = json!({"group":"g", "module":"direct", "version":{"requires":"2"}, "excludes":[{"group":"excluded","module":"child"}]});
        let catalog = json!({"group":"g", "module":"catalog", "version":{"requires":"1.2"}, "excludes":[{"group":"whole-group","module":"*"},{"group":"*","module":"whole-module"}]});
        let constraint = json!({"group":"g", "module":"direct", "version":{"requires":"2","prefers":"4","rejects":["6"]},"constraint":true});
        assert_eq!(
            model["requirements"]["compileClasspath"],
            json!([direct, catalog, constraint]),
            "{script}"
        );
        assert_eq!(
            model["requirements"]["runtimeClasspath"],
            json!([
                {"group":"g","module":"runtime","version":{"prefers":"7"},"constraint":true},
                direct, catalog, constraint
            ]),
            "{script}"
        );
    }
}

#[test]
#[ignore = "requires Gradle 8.14.3 on Java 17; set STRUO_TEST_GRADLE"]
fn gradle_owned_java_rich_dependencies_match_native_oracle() {
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    for script in ["build.gradle", "build.gradle.kts"] {
        let root = tempfile::tempdir().unwrap();
        let files = java_dependency_value_files(script);
        for (path, source) in files.as_object().unwrap() {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source.as_str().unwrap()).unwrap();
        }
        let init = root.path().join("oracle.gradle");
        std::fs::write(
            &init,
            r"
import groovy.json.JsonOutput
gradle.projectsEvaluated {
    def p = gradle.rootProject
    def requirements = [:]
    ['compileClasspath', 'runtimeClasspath'].each { name ->
        def c = p.configurations.getByName(name)
        requirements[name] = (c.allDependencies + c.allDependencyConstraints).collect { d ->
            def v = d.versionConstraint
            def version = [:]
            if (v.requiredVersion) version.requires = v.requiredVersion
            if (v.preferredVersion) version.prefers = v.preferredVersion
            if (v.strictVersion) version.strictly = v.strictVersion
            if (v.rejectedVersions) version.rejects = v.rejectedVersions
            def result = [group: d.group, module: d.name, version: version]
            if (d instanceof org.gradle.api.artifacts.DependencyConstraint) result.constraint = true
            else if (d.excludeRules) result.excludes = d.excludeRules.collect { rule -> [group:rule.group ?: '*', module:rule.module ?: '*'] }
            result
        }
    }
    println('STRUO_ORACLE=' + JsonOutput.toJson(requirements))
}
",
        )
        .unwrap();
        let output = std::process::Command::new(&gradle)
            .current_dir(root.path())
            .args([
                "--offline",
                "--no-daemon",
                "--no-watch-fs",
                "--max-workers=1",
                "--quiet",
                "--init-script",
            ])
            .arg(init)
            .arg("help")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let oracle: Value = serde_json::from_str(
            stdout
                .lines()
                .find_map(|line| line.strip_prefix("STRUO_ORACLE="))
                .unwrap(),
        )
        .unwrap();
        let model = declarations(&files, &["compileClasspath", "runtimeClasspath"]).unwrap();
        for configuration in ["compileClasspath", "runtimeClasspath"] {
            for constraints in [false, true] {
                let select = |values: &Value| {
                    values
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|value| {
                            value["constraint"].as_bool().unwrap_or(false) == constraints
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    select(&model["requirements"][configuration]),
                    select(&oracle[configuration]),
                    "{script}: {configuration}, constraints={constraints}"
                );
            }
        }
    }
}

#[test]
fn gradle_owned_java_configuration_callbacks_and_copy_preserve_native_boundaries() {
    for script in ["build.gradle", "build.gradle.kts"] {
        let model = declarations(
            &java_configuration_value_files(script, false),
            &["compileClasspath", "runtimeClasspath"],
        )
        .unwrap();
        let compile = model["requirements"]["compileClasspath"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|value| value["constraint"] != true)
            .map(|value| {
                (
                    value["module"].as_str().unwrap(),
                    value["version"]["requires"].as_str().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            compile,
            [
                ("base", "1"),
                ("with", "12"),
                ("fallback", "13"),
                ("ancestor", "2"),
                ("populated", "3")
            ],
            "{script}"
        );
        assert_eq!(model["compilation"]["compiler_args"][1], "13", "{script}");
        assert_eq!(
            model["dependency_locking"],
            json!({"compileClasspath":"DEFAULT"})
        );
        let copied = declarations(
            &java_configuration_value_files(script, true),
            &["compileClasspath", "compileClasspathCopy"],
        )
        .unwrap();
        let names = |configuration: &str| {
            copied["requirements"][configuration]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value["module"].as_str().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("compileClasspath"), ["base", "later"]);
        assert_eq!(names("compileClasspathCopy"), ["base"]);
        assert_eq!(
            copied["configuration_attributes"]["compileClasspathCopy"],
            copied["configuration_attributes"]["compileClasspath"]
        );
    }
    for (extra, expected) in [
        ("gradle.projectsEvaluated { dependencies { implementation 'g:late:4' } }", "late"),
        ("configurations.implementation.withDependencies { add(project.dependencies.create('g:late:4')) }", "late"),
        ("configurations { extra }; configurations.extra.defaultDependencies { add(project.dependencies.create('g:late:4')) }; configurations.implementation.extendsFrom(configurations.extra)", "late"),
    ] {
        let model = declarations(&json!({"build.gradle": format!("plugins {{ id 'java-library' }}\ndependencies {{ implementation 'g:base:1' }}\n{extra}")}), &["compileClasspath"]).unwrap();
        assert_eq!(model["requirements"]["compileClasspath"][1]["module"], expected);
    }
}

fn java_configuration_value_files(script: &str, copy: bool) -> Value {
    let (plugin, variable, task) = if script == "build.gradle.kts" {
        (
            "`java-library`",
            "var selected = 8",
            "tasks.compileJava { options.release.set(selected) }",
        )
    } else {
        (
            "id 'java-library'",
            "def selected = 8",
            "tasks.named('compileJava') { options.release = selected }",
        )
    };
    let source = if copy {
        format!(
            r#"plugins {{ {plugin} }}
dependencies {{ implementation("g:base:1") }}
configurations.getByName("compileClasspath").resolutionStrategy.activateDependencyLocking()
configurations.add(configurations.getByName("compileClasspath").copyRecursive())
dependencies {{ implementation("g:later:2") }}
"#
        )
    } else {
        format!(
            r#"plugins {{ {plugin} }}
{variable}
{task}
configurations.create("fallbackBucket")
configurations.create("populatedBucket")
configurations.create("ancestorBucket")
configurations.create("unselectedBucket")
configurations.getByName("implementation").extendsFrom(configurations.getByName("fallbackBucket"), configurations.getByName("populatedBucket"))
configurations.getByName("fallbackBucket").extendsFrom(configurations.getByName("ancestorBucket"))
dependencies {{
    implementation("g:base:1")
    add("ancestorBucket", "g:ancestor:2")
    add("populatedBucket", "g:populated:3")
    constraints {{ add("fallbackBucket", "g:constraint:1") }}
}}
gradle.projectsEvaluated {{ selected += 1 }}
afterEvaluate {{ selected = 11 }}
configurations.getByName("implementation").withDependencies {{ add(project.dependencies.create("g:with:$selected")) }}
configurations.getByName("fallbackBucket").defaultDependencies {{ selected += 1 }}
configurations.getByName("fallbackBucket").defaultDependencies {{ add(project.dependencies.create("g:fallback:$selected")) }}
configurations.getByName("fallbackBucket").defaultDependencies {{ selected = 17 }}
configurations.getByName("populatedBucket").defaultDependencies {{ selected = 17 }}
configurations.getByName("unselectedBucket").withDependencies {{ selected = 17 }}
configurations.getByName("compileClasspath").resolutionStrategy.activateDependencyLocking()
configurations.getByName("runtimeClasspath").resolutionStrategy.deactivateDependencyLocking()
"#
        )
    };
    json!({script:source,"settings.gradle":"rootProject.name='configuration-semantics'"})
}

#[test]
#[ignore = "requires Gradle 8.14.3 on Java 17; set STRUO_TEST_GRADLE"]
fn gradle_owned_java_configuration_lifecycle_matches_native_oracle() {
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    for script in ["build.gradle", "build.gradle.kts"] {
        for copy in [false, true] {
            let files = java_configuration_value_files(script, copy);
            let configurations = if copy {
                vec!["compileClasspath", "compileClasspathCopy"]
            } else {
                vec!["compileClasspath", "runtimeClasspath"]
            };
            let root = tempfile::tempdir().unwrap();
            for (path, source) in files.as_object().unwrap() {
                std::fs::write(root.path().join(path), source.as_str().unwrap()).unwrap();
            }
            let init = root.path().join("oracle.gradle");
            std::fs::write(&init, format!(r"
import groovy.json.JsonOutput
gradle.projectsEvaluated {{
    def p = gradle.rootProject
    p.tasks.register('declarationOracle') {{ doLast {{
        def names = JsonOutput.toJson({names})
        names = new groovy.json.JsonSlurper().parseText(names)
        def requirements = [:]
        def attributes = [:]
        def locking = [:]
        names.each {{ name ->
            def c = p.configurations.getByName(name)
            requirements[name] = c.incoming.dependencies.collect {{ d -> [group:d.group,module:d.name,version:[requires:d.version]] }}
            requirements[name].addAll(c.allDependencyConstraints.collect {{ d -> [group:d.group,module:d.name,version:[requires:d.version],constraint:true] }})
            attributes[name] = c.attributes.keySet().collectEntries {{ key ->
                def value = c.attributes.getAttribute(key)
                [(key.name): value instanceof Named ? value.name : value]
            }}
            if (c.resolutionStrategy.dependencyLockingEnabled) locking[name] = 'DEFAULT'
        }}
        def task = p.tasks.named('compileJava').get()
        def release = task.options.release.orNull
        println('STRUO_CONFIG_ORACLE=' + JsonOutput.toJson([requirements:requirements, configuration_attributes:attributes, dependency_locking:locking, release:release]))
    }} }}
}}
", names=json!(configurations))).unwrap();
            let output = std::process::Command::new(&gradle)
                .current_dir(root.path())
                .args([
                    "--offline",
                    "--no-daemon",
                    "--no-watch-fs",
                    "--max-workers=1",
                    "--quiet",
                    "--init-script",
                ])
                .arg(init)
                .arg("declarationOracle")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{script}, copy={copy}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let stdout = String::from_utf8_lossy(&output.stdout);
            let oracle: Value = serde_json::from_str(
                stdout
                    .lines()
                    .find_map(|line| line.strip_prefix("STRUO_CONFIG_ORACLE="))
                    .unwrap(),
            )
            .unwrap();
            let model = declarations(&files, &configurations).unwrap();
            for field in ["configuration_attributes", "dependency_locking"] {
                assert_eq!(
                    model[field], oracle[field],
                    "{script}, copy={copy}: {field}"
                );
            }
            for configuration in configurations {
                for constraints in [false, true] {
                    let select = |value: &Value| {
                        value
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|d| d["constraint"].as_bool().unwrap_or(false) == constraints)
                            .cloned()
                            .collect::<Vec<_>>()
                    };
                    assert_eq!(
                        select(&model["requirements"][configuration]),
                        select(&oracle["requirements"][configuration]),
                        "{script}, copy={copy}: {configuration}, constraints={constraints}"
                    );
                }
            }
            if !copy {
                assert_eq!(
                    model["compilation"]["compiler_args"][1],
                    oracle["release"].as_i64().unwrap().to_string()
                );
            }
        }
    }
}

#[test]
fn gradle_owned_reader_rejects_unmodeled_syntax_plugins_and_settings() {
    let baseline = "plugins { id 'java-library' }\n";
    for extra in [
        "apply from: 'helper.gradle'",
        "if (true) { dependencies { unsupported 'g:conditional:1' } }",
        "gradle.projectsEvaluated { unsupported() }",
        "configurations.implementation.withDependencies { unsupported() }",
        "configurations { extra }; configurations.extra.defaultDependencies { unsupported() }; configurations.implementation.extendsFrom(configurations.extra)",
        "configurations.implementation.extendsFrom(configurations.extra)",
        "configurations.compileClasspath.resolutionStrategy.failOnVersionConflict()",
        "configurations.implementation.withDependencies { add(project.dependencies.create('g:late:1')) }; configurations.add(configurations.compileClasspath.copyRecursive())",
        "dependencies { implementation libs.lib }",
        "dependencies { implementation(\"g:lib:$version\") }",
        "dependencies { implementation('g:lib:1') { exclude typo: 'g' } }",
        "dependencies { implementation('g:lib:1') { exclude group: 1 } }",
        "dependencies { implementation('g:lib:1') { exclude group: 'first', group: 'second' } }",
        "dependencies { constraints { implementation('g:lib:1') { version { branch = 'unsupported' } } } }",
        "dependencies { implementation project(':child') }",
        "repositories { maven { url = uri('https://repo.example'); content { includeGroup 'g' } } }",
        "repositories { maven { } }",
        "repositories { maven { url = uri('../repo') } }",
        "repositories { maven { url = uri('http://insecure.example') } }",
        "dependencies { implementation('g:lib:1';) }",
        "tasks.named('compileJava') { doFirst { println 'custom' } }",
        "java { toolchain { languageVersion = JavaLanguageVersion.of(11) } }",
        "tasks.named('compileJava') { options.unknown = false }",
        "tasks.named('compileJava') { options.debug = 'false' }",
        "plugins { id 'org.jetbrains.kotlin.jvm' version '2.2.0' }",
        "plugins { id 'com.android.library' }",
        "dependencyLocking { lockMode = LockMode.LENIENT }",
        "dependencies { implementation 'g:lib:1' }; println 'must not execute'",
        "dependencies { implementation 'g:lib:1'",
        "/* unterminated",
    ] {
        let error = declarations(&json!({"build.gradle": format!("{baseline}{extra}")}), &["compileClasspath"]).unwrap_err();
        assert!(error.contains("gradle_dsl_unsupported"), "{extra}: {error}");
        assert!(error.contains("build.gradle"), "{extra}: {error}");
    }
    for settings in [
        "include(\":child\")",
        "includeBuild(\"build-logic\")",
        "dependencyResolutionManagement { repositoriesMode.finalizeValue() }",
        "pluginManagement { resolutionStrategy { eachPlugin { useVersion(\"1\") } } }",
        "gradle.rootProject { dependencies { implementation(\"g:late:1\") } }",
    ] {
        let error = declarations(
            &json!({"build.gradle": baseline, "settings.gradle.kts": settings}),
            &["compileClasspath"],
        )
        .unwrap_err();
        assert!(error.contains("settings.gradle.kts"), "{settings}: {error}");
        assert!(
            error.contains("gradle_dsl_unsupported"),
            "{settings}: {error}"
        );
    }
    let error = declarations(
        &json!({"build.gradle": baseline, "buildSrc/build.gradle": ""}),
        &["compileClasspath"],
    )
    .unwrap_err();
    assert!(error.contains("Custom build logic"), "{error}");
    let error = declarations(
        &json!({"build.gradle": baseline}),
        &["compileClasspathCopy"],
    )
    .unwrap_err();
    assert!(error.contains("resolvable Java"), "{error}");
}

#[test]
fn gradle_owned_comments_locking_and_repository_literals_are_not_executed() {
    let model = declarations(&json!({"build.gradle": "/* plugins { id 'evil' } */\napply plugin: 'java-library'\n// dependencies { implementation 'wrong:ignored:9' }\nrepositories { maven { url = uri('https://repo.example/maven') } }\ndependencies { implementation(\n'g:lib:2'\n) }\ndependencyLocking { lockAllConfigurations(); lockMode = LockMode.STRICT }"}), &["compileClasspath"]).unwrap();
    assert_eq!(
        model["requirements"]["compileClasspath"],
        json!([{"group":"g", "module":"lib", "version":{"requires":"2"}}])
    );
    assert_eq!(
        model["repositories"],
        json!([{"url":"https://repo.example/maven", "metadata_sources":["mavenPom"]}])
    );
    assert_eq!(
        model["dependency_locking"],
        json!({"compileClasspath":"STRICT"})
    );
}

fn java_repository_files(script: &str) -> Value {
    let header = if script == "build.gradle.kts" {
        "plugins { java }\nval selected = \"repo space+#%\""
    } else {
        "plugins { id 'java' }\ndef selected = 'repo space+#%'"
    };
    json!({script:format!(r#"{header}
repositories {{
    maven {{ url = uri("https://replaced.example")
        url = uri("nested/../$selected") }}
    if (false) {{ maven {{ url = uri("../outside") }} }}
    mavenCentral()
}}
"#),"settings.gradle":"rootProject.name='repository-semantics'"})
}

#[test]
fn gradle_owned_java_repositories_evaluate_relative_paths_and_assignment_order() {
    for script in ["build.gradle", "build.gradle.kts"] {
        let root = tempfile::tempdir().unwrap();
        let (_, result) = with_active_store(
            AnalysisStore::new(
                root.path().to_owned(),
                "app".into(),
                ".struo/out/app/gradle".into(),
            ),
            || {
                super::gradle_dependencies::eval(&format!("_gradle_owned_declarations(json_decode({}), ['compileClasspath'], package = 'app')", Value::from(java_repository_files(script).to_string())))
            },
        );
        let model = result.unwrap()["output"].clone();
        assert_eq!(
            model["repositories"][0]["url"],
            format!("file://{}/app/repo%20space%2B%23%25", root.path().display())
        );
        assert_eq!(model["repositories"].as_array().unwrap().len(), 2);
        assert_eq!(
            model["repositories"][1]["url"],
            "https://repo.maven.apache.org/maven2"
        );
    }
}

#[test]
#[ignore = "requires Gradle 8.14.3 on Java 17; set STRUO_TEST_GRADLE"]
fn gradle_owned_java_repositories_match_native_oracle() {
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    for script in ["build.gradle", "build.gradle.kts"] {
        let root = tempfile::tempdir().unwrap();
        let files = java_repository_files(script);
        for (path, source) in files.as_object().unwrap() {
            std::fs::write(root.path().join(path), source.as_str().unwrap()).unwrap();
        }
        let init = root.path().join("oracle.gradle");
        std::fs::write(&init, r#"
import groovy.json.JsonOutput
gradle.projectsEvaluated {
    println('STRUO_REPOSITORY_ORACLE=' + JsonOutput.toJson(gradle.rootProject.repositories.collect { r ->
        [url:r.url.toString().replaceFirst('^file:/+', 'file:///'), metadata_sources:['gradleMetadata','mavenPom','artifact'].findAll { r.metadataSources."is${it.capitalize()}Enabled"() }]
    }))
}
"#).unwrap();
        let output = std::process::Command::new(&gradle)
            .current_dir(root.path())
            .args([
                "--offline",
                "--no-daemon",
                "--no-watch-fs",
                "--max-workers=1",
                "--quiet",
                "--init-script",
            ])
            .arg(init)
            .arg("help")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let oracle: Value = serde_json::from_str(
            stdout
                .lines()
                .find_map(|line| line.strip_prefix("STRUO_REPOSITORY_ORACLE="))
                .unwrap(),
        )
        .unwrap();
        let (_, result) = with_active_store(
            AnalysisStore::new(
                root.path().to_owned(),
                String::new(),
                ".struo/out/gradle".into(),
            ),
            || declarations(&files, &["compileClasspath"]),
        );
        let normalize = |mut values: Value| {
            for repository in values.as_array_mut().unwrap() {
                let parsed = url::Url::parse(repository["url"].as_str().unwrap()).unwrap();
                repository["url"] = if parsed.scheme() == "file" {
                    json!(parsed.to_file_path().unwrap())
                } else {
                    json!(parsed.as_str().trim_end_matches('/'))
                };
            }
            values
        };
        assert_eq!(
            normalize(result.unwrap()["repositories"].clone()),
            normalize(oracle),
            "{script}"
        );
    }
}

#[test]
fn gradle_owned_snapshot_preserves_binary_source_and_resource_membership() {
    for path in [
        "src/main/java/Binary.java",
        "src/test/java/Other.java",
        "src/main/resources/images/pixel.bin",
    ] {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("app").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, [0xff, 0xfe]).unwrap();
        std::fs::write(root.path().join("app/build.gradle.kts"), "plugins { java }").unwrap();
        let context = json!({"label":{"package":"app","name":"gradle","id":"app/gradle"},"attr":{},"files":{"build.gradle.kts":"plugins { java }"}});
        let (_, result) = with_active_store(
            AnalysisStore::new(
                root.path().to_owned(),
                "app".into(),
                ".struo/out/app/gradle".into(),
            ),
            || {
                super::gradle_dependencies::eval(&format!(
                    "_gradle_owned_document(_gradle_capture_workspace(json_decode({}))[\"files\"], inventory = _gradle_capture_workspace(json_decode({}))[\"inventory\"])",
                    Value::from(context.to_string()),
                    Value::from(context.to_string())
                ))
            },
        );
        let model = result.unwrap()["output"].clone();
        assert!(
            model["file_paths"]
                .as_array()
                .unwrap()
                .contains(&json!(path)),
            "{path}: {model}"
        );
    }
}

#[test]
fn gradle_owned_workspace_has_complete_java_graph_without_loader_actions() {
    let root = tempfile::tempdir().unwrap();
    let context = json!({
        "label": {"package": "app", "name": "gradle", "id": "app/gradle"},
        "attr": {},
        "files": {"build.gradle": "plugins { id 'java-library' }", "settings.gradle": "", "src/main/java/Main.java": "class Main {}"},
    });
    for (path, contents) in context["files"].as_object().unwrap() {
        let file = root.path().join("app").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, contents.as_str().unwrap()).unwrap();
    }
    let (store, result) = with_active_store(
        AnalysisStore::new(
            root.path().to_owned(),
            "app".into(),
            ".struo/out/app/gradle".into(),
        ),
        || {
            super::gradle_dependencies::eval(&format!(
                "_gradle_workspace_resolver(json_decode({}))",
                Value::from(context.to_string())
            ))
        },
    );
    let result = result.unwrap()["output"].clone();
    assert_eq!(result["roots"], json!(["compileJava"]));
    assert_eq!(result["deferred"], json!([]));
    assert!(store.actions.is_empty());
    let targets = result["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 2, "{result}");
    let compile = targets
        .iter()
        .find(|target| target["name"] == "compileJava")
        .unwrap();
    assert_eq!(compile["srcs"], json!(["src/main/java/Main.java"]));
    assert_eq!(
        compile["deps"],
        json!(["./gradle.configuration.compileClasspath"])
    );
    assert!(targets.iter().any(
        |target| target["name"] == "gradle.configuration.compileClasspath"
            && target["kind"] == "gradle_classpath"
    ));

    let sources = root.path().join("app/src/main/java/example/build");
    std::fs::create_dir_all(&sources).unwrap();
    std::fs::write(
        sources.join("Uncaptured.java"),
        b"class Uncaptured { String value = \"caf\xe9\"; }",
    )
    .unwrap();
    let (_, result) = with_active_store(
        AnalysisStore::new(
            root.path().to_owned(),
            "app".into(),
            ".struo/out/app/gradle".into(),
        ),
        || {
            super::gradle_dependencies::eval(&format!(
                "_gradle_workspace_resolver(json_decode({}))",
                Value::from(context.to_string())
            ))
        },
    );
    let result = result.unwrap()["output"].clone();
    let compile = result["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["name"] == "compileJava")
        .unwrap();
    assert_eq!(
        compile["srcs"],
        json!([
            "src/main/java/Main.java",
            "src/main/java/example/build/Uncaptured.java"
        ])
    );
}

#[test]
fn gradle_owned_direct_declaration_producer_has_no_process_actions() {
    let root = tempfile::tempdir().unwrap();
    let context = json!({"label": {"package":"", "name":"declarations", "id":"declarations"}, "srcs": [], "attr": {"configurations":["compileClasspath"], "declaration_files":{"build.gradle":"plugins { id 'java-library' }"}}});
    let (store, result) = with_active_store(
        AnalysisStore::new(
            root.path().to_owned(),
            String::new(),
            ".struo/out/declarations".into(),
        ),
        || {
            super::gradle_dependencies::eval(&format!(
                "_gradle_declarations_impl(json_decode({}))",
                Value::from(context.to_string())
            ))
        },
    );
    result.unwrap();
    assert!(
        store.actions.iter().all(|action| action.argv.is_empty()),
        "{:?}",
        store.actions
    );
}

#[test]
fn gradle_owned_settings_repository_modes_choose_whole_repository_lists() {
    for script in ["build.gradle", "build.gradle.kts"] {
        for mode in ["PREFER_PROJECT", "PREFER_SETTINGS", "FAIL_ON_PROJECT_REPOS"] {
            for project_repositories in [false, true] {
                for settings_repositories in [false, true] {
                    let settings = format!(
                        "dependencyResolutionManagement {{ repositoriesMode.set(RepositoriesMode.{mode}); {} }}",
                        if settings_repositories { "repositories { google() }" } else { "" }
                    );
                    let build = format!(
                        "plugins {{ id(\"java-library\") }}\n{}\ndependencies {{ implementation(\"g:api:1\"); runtimeOnly(\"g:runtime:2\") }}",
                        if project_repositories { "repositories { mavenCentral() }" } else { "" }
                    );
                    let result = declarations(
                        &json!({script:build,"settings.gradle.kts":settings}),
                        &["compileClasspath", "runtimeClasspath"],
                    );
                    if mode == "FAIL_ON_PROJECT_REPOS" && project_repositories {
                        assert!(result.unwrap_err().contains("FAIL_ON_PROJECT_REPOS"));
                        continue;
                    }
                    let model = result.unwrap();
                    let expected = if mode == "PREFER_PROJECT" && project_repositories {
                        vec!["https://repo.maven.apache.org/maven2"]
                    } else if settings_repositories {
                        vec!["https://dl.google.com/dl/android/maven2"]
                    } else {
                        vec![]
                    };
                    assert_eq!(
                        model["repositories"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|r| r["url"].as_str().unwrap())
                            .collect::<Vec<_>>(),
                        expected,
                        "{script} {mode}"
                    );
                    assert_eq!(
                        model["requirements"]["compileClasspath"],
                        json!([{"group":"g","module":"api","version":{"requires":"1"}}])
                    );
                    assert_eq!(
                        model["requirements"]["runtimeClasspath"],
                        json!([{"group":"g","module":"runtime","version":{"requires":"2"}}, {"group":"g","module":"api","version":{"requires":"1"}}])
                    );
                }
            }
        }
    }
}

fn repository_mode_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for repository in ["settings-repo", "project-repo"] {
        let module = root.path().join(repository).join("g/api/1");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(module.join("api-1.pom"), "<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>api</artifactId><version>1</version></project>").unwrap();
        std::fs::write(module.join("api-1.jar"), repository).unwrap();
    }
    std::fs::write(root.path().join("oracle.gradle"), r"
import groovy.json.JsonOutput
gradle.projectsEvaluated {
    def p = gradle.rootProject
    def result = ['compileClasspath', 'runtimeClasspath', 'testCompileClasspath', 'testRuntimeClasspath'].collectEntries { name ->
        [(name): p.configurations.getByName(name).files.collect { it.text }]
    }
    println('STRUO_ORACLE=' + JsonOutput.toJson(result))
}
").unwrap();
    root
}

#[test]
#[ignore = "requires Gradle 8.14.3 on Java 17; set STRUO_TEST_GRADLE"]
fn gradle_owned_repository_modes_match_native_artifact_origins() {
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    for extension in ["gradle", "gradle.kts"] {
        let root = repository_mode_fixture();
        let settings_url = url::Url::from_directory_path(root.path().join("settings-repo"))
            .unwrap()
            .to_string();
        let project_url = url::Url::from_directory_path(root.path().join("project-repo"))
            .unwrap()
            .to_string();
        for (mode, project_repository) in [
            ("PREFER_PROJECT", true),
            ("PREFER_SETTINGS", true),
            ("FAIL_ON_PROJECT_REPOS", true),
            ("FAIL_ON_PROJECT_REPOS", false),
        ] {
            let settings = format!("rootProject.name = \"repository-modes\"\ndependencyResolutionManagement {{ repositoriesMode.set(RepositoriesMode.{mode}); repositories {{ maven {{ url = uri(\"{settings_url}\") }} }} }}");
            let build = format!("plugins {{ id(\"java-library\") }}\n{}\ndependencies {{ implementation(\"g:api:1\") }}", if project_repository { "repositories { maven { url = uri(\"project-repo\") } }" } else { "" });
            let build_path = format!("build.{extension}");
            let settings_path = format!("settings.{extension}");
            std::fs::write(root.path().join(&build_path), &build).unwrap();
            std::fs::write(root.path().join(&settings_path), &settings).unwrap();
            let native = std::process::Command::new(&gradle)
                .current_dir(root.path())
                .args([
                    "--offline",
                    "--no-daemon",
                    "--no-watch-fs",
                    "--max-workers=1",
                    "--quiet",
                    "--init-script",
                ])
                .arg(root.path().join("oracle.gradle"))
                .arg("help")
                .output()
                .unwrap();
            let (_, owned) = with_active_store(
                AnalysisStore::new(root.path().to_owned(), String::new(), ".struo/out".into()),
                || {
                    declarations(
                        &json!({build_path:build, settings_path:settings}),
                        &[
                            "compileClasspath",
                            "runtimeClasspath",
                            "testCompileClasspath",
                            "testRuntimeClasspath",
                        ],
                    )
                },
            );
            if mode == "FAIL_ON_PROJECT_REPOS" && project_repository {
                assert!(
                    !native.status.success(),
                    "native accepted forbidden project repository"
                );
                assert!(String::from_utf8_lossy(&native.stderr).contains("repository"));
                assert!(owned.unwrap_err().contains("FAIL_ON_PROJECT_REPOS"));
                continue;
            }
            assert!(
                native.status.success(),
                "{extension} {mode}: {}",
                String::from_utf8_lossy(&native.stderr)
            );
            let stdout = String::from_utf8_lossy(&native.stdout);
            let actual: Value = serde_json::from_str(
                stdout
                    .lines()
                    .find_map(|line| line.strip_prefix("STRUO_ORACLE="))
                    .unwrap(),
            )
            .unwrap();
            let expected = if mode == "PREFER_PROJECT" {
                "project-repo"
            } else {
                "settings-repo"
            };
            assert_eq!(
                actual,
                json!({"compileClasspath":[expected],"runtimeClasspath":[expected],"testCompileClasspath":[expected],"testRuntimeClasspath":[expected]})
            );
            let model = owned.unwrap();
            assert_eq!(
                model["repositories"][0]["url"],
                if mode == "PREFER_PROJECT" {
                    project_url.trim_end_matches('/')
                } else {
                    settings_url.trim_end_matches('/')
                }
            );
            assert_eq!(model["repositories"].as_array().unwrap().len(), 1);
            for configuration in actual.as_object().unwrap().keys() {
                assert_eq!(
                    model["requirements"][configuration],
                    json!([{"group":"g","module":"api","version":{"requires":"1"}}])
                );
            }
        }
    }
}

#[test]
fn gradle_owned_public_loading_preserves_sources_edges_and_rejects_settings_changes() {
    for (script, source, settings, setting) in [
        (
            "build.gradle",
            "plugins { id 'java-library' }",
            "settings.gradle",
            "pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } }\nrootProject.name = 'owned'\ndependencyResolutionManagement { repositories { mavenCentral() } }",
        ),
        (
            "build.gradle.kts",
            "plugins { `java-library` }",
            "settings.gradle.kts",
            "pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } }\nrootProject.name = \"owned\"\ndependencyResolutionManagement { repositories { mavenCentral() } }",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(script), source).unwrap();
        std::fs::write(root.path().join(settings), setting).unwrap();
        std::fs::create_dir_all(root.path().join("src/main/java")).unwrap();
        std::fs::write(root.path().join("src/main/java/Main.java"), "class Main {}").unwrap();
        std::fs::write(root.path().join("struo.star"), r#"gradle_workspace(
    name = "gradle",
    gradle_home = "/must-not-invoke-gradle",
    java_home = "/must-not-invoke-java-during-loading",
    resolver_inputs = ["*.gradle", "*.gradle.kts", "src/**/*.java"],
)
"#).unwrap();
        let graph = struo_frontend::load_graph_workspace(root.path()).unwrap();
        assert_eq!(graph.len(), 3, "{graph:?}");
        assert!(graph
            .iter()
            .all(|target| target.diagnostics.is_empty() && target.deferred.is_none()));
        let compile = graph
            .iter()
            .find(|target| target.kind == "gradle_java_compile")
            .unwrap();
        assert_eq!(compile.srcs, ["src/main/java/Main.java"]);
        assert_eq!(compile.deps, ["gradle.configuration.compileClasspath"]);
        let owner = graph
            .iter()
            .find(|target| target.kind == "gradle_workspace")
            .unwrap();
        assert_eq!(owner.deps, ["compileJava"]);
        std::fs::remove_file(root.path().join("struo.star")).unwrap();
        let started = std::time::Instant::now();
        let native_graph = struo_frontend::load_graph_workspace(root.path()).unwrap();
        let initial = started.elapsed();
        let started = std::time::Instant::now();
        let repeated = struo_frontend::load_graph_workspace(root.path()).unwrap();
        println!("Gradle settings native {script}: first-path={initial:?}, repeated={:?}", started.elapsed());
        assert_eq!(native_graph.len(), 3, "{native_graph:#?}");
        assert_eq!(repeated.len(), native_graph.len());
        assert!(native_graph.iter().chain(&repeated).all(|target| target.diagnostics.is_empty() && target.deferred.is_none()));
        std::fs::write(root.path().join(script), format!("{source}\nrepositories {{ mavenCentral() }}")).unwrap();
        for mode in ["PREFER_PROJECT", "PREFER_SETTINGS", "FAIL_ON_PROJECT_REPOS"] {
            std::fs::write(root.path().join(settings), format!("dependencyResolutionManagement {{ repositoriesMode.set(RepositoriesMode.{mode}); repositories {{ google() }} }}")).unwrap();
            let selected = struo_frontend::load_graph_workspace(root.path()).unwrap();
            if mode == "FAIL_ON_PROJECT_REPOS" {
                assert!(selected.iter().flat_map(|t| &t.diagnostics).any(|d| d.code == "gradle_dsl_unsupported" && d.message.contains(mode)));
                assert!(!selected.iter().any(|t| t.kind == "gradle_java_compile"));
            } else {
                assert_eq!(selected.len(), 3);
                assert!(selected.iter().all(|t| t.diagnostics.is_empty() && t.deferred.is_none()));
                let compile = selected.iter().find(|t| t.kind == "gradle_java_compile").unwrap();
                assert_eq!(compile.srcs, ["src/main/java/Main.java"]);
                assert_eq!(compile.deps, ["gradle.configuration.compileClasspath"]);
                assert_eq!(selected.iter().find(|t| t.kind == "gradle_workspace").unwrap().deps, ["compileJava"]);
            }
        }
        std::fs::write(root.path().join(settings), "include(\":child\")").unwrap();
        let rejected = struo_frontend::load_graph_workspace(root.path()).unwrap();
        assert!(rejected
            .iter()
            .flat_map(|target| &target.diagnostics)
            .any(|diagnostic| diagnostic.code == "gradle_dsl_unsupported"
                && diagnostic.message.contains(settings)));
        assert!(!rejected
            .iter()
            .any(|target| target.kind == "gradle_java_compile"));
    }
}

#[test]
fn gradle_discovery_respects_explicit_android_application_inputs() {
    for script in ["build.gradle", "build.gradle.kts"] {
        for inputs in [
            "android/**/*",
            "android/build.gradle*",
            "unrelated/**/*",
            "**/*",
        ] {
            let root = tempfile::tempdir().unwrap();
            for directory in ["android", "sibling"] {
                std::fs::create_dir(root.path().join(directory)).unwrap();
                std::fs::write(root.path().join(directory).join(script), "").unwrap();
            }
            std::fs::write(
                root.path().join("struo.star"),
                format!(
                    "workspace(projects = ['android', 'sibling'])\nreact_native_android_application(name='mobile', srcs=['{inputs}'], exclude_srcs=['sibling/**/*'])\n"
                ),
            )
            .unwrap();
            let targets = struo_frontend::load_workspace(root.path()).unwrap();
            let discovered = targets
                .iter()
                .filter(|target| target.kind == "gradle_workspace")
                .map(|target| target.package.as_str())
                .collect::<Vec<_>>();
            let expected = if inputs == "unrelated/**/*" {
                vec!["android", "sibling"]
            } else {
                vec!["sibling"]
            };
            assert_eq!(discovered, expected, "{script}: {inputs}");
        }
    }
}

#[test]
fn gradle_owned_native_discovery_rejects_unsupported_plugins_without_partial_java_graphs() {
    for plugins in [
        "kotlin(\"jvm\") version \"2.4.21\"",
        "kotlin(\"multiplatform\") version \"2.4.21\"",
        "id(\"com.android.library\") version \"8.10.1\"",
        "java; kotlin(\"jvm\") version \"2.4.21\"",
        "id(\"java-library\") version \"1\"",
    ] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("build.gradle.kts"),
            format!("plugins {{ {plugins} }}"),
        )
        .unwrap();
        let graph = struo_frontend::load_graph_workspace(root.path()).unwrap();
        assert!(
            graph
                .iter()
                .flat_map(|target| &target.diagnostics)
                .any(|diagnostic| diagnostic.code == "gradle_dsl_unsupported"),
            "{plugins}: {graph:#?}"
        );
        assert!(
            !graph
                .iter()
                .any(|target| target.kind == "gradle_java_compile"
                    || target.kind == "gradle_classpath"),
            "{plugins}: {graph:#?}"
        );
    }
}

#[test]
fn gradle_owned_native_mode_emits_metadata_requests_without_extraction() {
    let result = super::gradle_dependencies::resolve(&[
        ("build.gradle", "plugins { id 'java-library' }\nrepositories { mavenCentral() }\ndependencies { implementation 'g:lib:2' }"),
        ("gradle/verification-metadata.xml", "<verification-metadata><configuration><verify-metadata>false</verify-metadata></configuration><components/></verification-metadata>"),
    ], &json!({"metadata_mode":"native", "configurations":["compileClasspath"], "lock_mode":"update", "metadata_refresh":"owned-fixture", "artifacts":{}})).unwrap();
    let targets = result["targets"].as_array().unwrap();
    assert!(!targets.is_empty());
    assert!(
        targets
            .iter()
            .all(|target| target["kind"] == "gradle_metadata_response"),
        "{result}"
    );
    assert_eq!(
        targets[0]["attrs"]["url"],
        "https://repo.maven.apache.org/maven2/g/lib/2/lib-2.pom"
    );
    assert_eq!(
        result["roots"],
        json!(["deps.configuration.compileClasspath"])
    );
    assert_eq!(result["deferred"].as_array().unwrap().len(), 1);
}

#[test]
fn gradle_literal_source_globs_preserve_brackets_and_reject_decoys() {
    let root = tempfile::tempdir().unwrap();
    for directory in ["example[1]", "example1", "example[", "example]"] {
        let directory = root.path().join("app/src/main/java").join(directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("Api.java"), "class Api {}").unwrap();
    }
    let paths = json!([
        "src/main/java/example[1]/Api.java",
        "src/main/java/example[/Api.java",
        "src/main/java/example]/Api.java",
        "src/main/java/missing[/Api.java"
    ]);
    let (_, result) = with_active_store(
        AnalysisStore::new(
            root.path().to_owned(),
            "app".into(),
            ".struo/out/app/gradle".into(),
        ),
        || {
            super::gradle_dependencies::eval(&format!(
                "glob([_glob_literal(path) for path in json_decode({})])",
                Value::from(paths.to_string())
            ))
        },
    );
    assert_eq!(
        result.unwrap()["output"],
        json!([
            "app/src/main/java/example[/Api.java",
            "app/src/main/java/example[1]/Api.java",
            "app/src/main/java/example]/Api.java"
        ])
    );
}

fn native_java_declarations(gradle: &str, root: &std::path::Path, script: &str) -> Value {
    let init = root.join("oracle.gradle");
    std::fs::write(&init, r"
import groovy.json.JsonOutput
gradle.projectsEvaluated {
    def p = gradle.rootProject
    def names = ['compileClasspath', 'runtimeClasspath', 'testCompileClasspath', 'testRuntimeClasspath']
    def requirements = [:]
    def attrs = [:]
    names.each { name ->
        def c = p.configurations.getByName(name)
        requirements[name] = c.allDependencies.collect { d -> [group: d.group, module: d.name, version: [requires: d.version]] }
        attrs[name] = c.attributes.keySet().collectEntries { key ->
            def value = c.attributes.getAttribute(key)
            [(key.name): value instanceof Named ? value.name : value]
        }
    }
    def task = p.tasks.named('compileJava').get()
    def options = task.options
    def argv = options.release.present ? ['--release', options.release.get().toString()] : ['-source', task.sourceCompatibility, '-target', task.targetCompatibility]
    argv.addAll(['-encoding', options.encoding ?: 'UTF-8', options.debug ? '-g' : '-g:none', '-proc:none'])
    if (options.deprecation) argv.add('-deprecation')
    if (!options.warnings) argv.add('-nowarn')
    if (options.verbose) argv.add('-verbose')
    println('STRUO_ORACLE=' + JsonOutput.toJson([requirements: requirements, configuration_attributes: attrs, compiler_args: argv]))
}
").unwrap();
    let output = std::process::Command::new(gradle)
        .current_dir(root)
        .args([
            "--offline",
            "--no-daemon",
            "--no-watch-fs",
            "--max-workers=1",
            "--quiet",
            "--init-script",
        ])
        .arg(init)
        .arg("help")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(
        stdout
            .lines()
            .find_map(|line| line.strip_prefix("STRUO_ORACLE="))
            .unwrap(),
    )
    .unwrap()
}

#[test]
#[ignore = "requires Gradle 8.14.3 on Java 17; set STRUO_TEST_GRADLE"]
fn gradle_owned_declarations_match_native_oracle_for_both_dsls() {
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap();
    for (script, settings, source, settings_source) in [
        (
            "build.gradle",
            "settings.gradle",
            include_str!("../../../../fixtures/gradle_owned/groovy/build.gradle"),
            include_str!("../../../../fixtures/gradle_owned/groovy/settings.gradle"),
        ),
        (
            "build.gradle.kts",
            "settings.gradle.kts",
            include_str!("../../../../fixtures/gradle_owned/kotlin/build.gradle.kts"),
            include_str!("../../../../fixtures/gradle_owned/kotlin/settings.gradle.kts"),
        ),
        (
            "build.gradle",
            "settings.gradle",
            "plugins { id 'java' }\njava { toolchain { languageVersion = JavaLanguageVersion.of(17) } }\nsourceCompatibility = '11'; targetCompatibility = '12'\ndef selected = 11\ntasks.named('compileJava') { options.release = selected; options.debug = false; options.encoding = 'UTF-16'; options.warnings = false; options.deprecation = true; options.verbose = true }\nselected = 12",
            "rootProject.name = 'compiler-options'",
        ),
        (
            "build.gradle.kts",
            "settings.gradle.kts",
            "plugins { java }\nval selected = 9 + 2\njava { sourceCompatibility = JavaVersion.VERSION_11; targetCompatibility = JavaVersion.VERSION_12; toolchain { languageVersion = JavaLanguageVersion.of(17) } }\ntasks.compileJava { if (selected == 11) { options.release.set(selected) } else { options.release.set(17) } }",
            "rootProject.name = \"compiler-options\"",
        ),
        (
            "build.gradle",
            "settings.gradle",
            "plugins { id 'java' }\njava { sourceCompatibility = JavaVersion.VERSION_1_8; targetCompatibility = sourceCompatibility }\ndef selected = 12\nif (JavaVersion.VERSION_11 == 11) { selected = 11 }\nif (sourceCompatibility == 8) { selected = 9 }\nif (sourceCompatibility != JavaVersion.VERSION_1_8) { selected = 7 }\nif (JavaVersion.VERSION_11 == JavaVersion.VERSION_12) { selected = 6 }\ntasks.named('compileJava') { options.release = selected }",
            "rootProject.name = 'enum-identity'",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(script), source).unwrap();
        std::fs::write(root.path().join(settings), settings_source).unwrap();
        let oracle = native_java_declarations(&gradle, root.path(), script);
        let model = declarations(
            &json!({script: source, settings: settings_source}),
            &[
                "compileClasspath",
                "runtimeClasspath",
                "testCompileClasspath",
                "testRuntimeClasspath",
            ],
        )
        .unwrap();
        assert_eq!(model["requirements"], oracle["requirements"], "{script}");
        assert_eq!(
            model["configuration_attributes"], oracle["configuration_attributes"],
            "{script}"
        );
        assert_eq!(model["compilation"]["compiler_args"], oracle["compiler_args"], "{script}: {source}");
    }
}
