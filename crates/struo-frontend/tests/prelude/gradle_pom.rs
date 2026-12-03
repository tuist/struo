use std::fmt::Write as _;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::gradle_dependencies::eval;
use super::gradle_selection::{coordinates, selection_with_inputs};

fn pom(name: &str, version: &str, body: &str) -> (String, String) {
    (format!("g:{name}:{version}"), format!("<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>{name}</artifactId><version>{version}</version>{body}</project>"))
}

fn resolve(
    poms: &[(String, String)],
    requirements: &Value,
    attributes: Value,
) -> Result<Value, String> {
    let mut paths = serde_json::Map::new();
    let mut inputs = vec![];
    let mut verification = String::from("<verification-metadata><components>");
    for (coordinate, source) in poms {
        let parts = coordinate.split(':').collect::<Vec<_>>();
        let (name, version) = (parts[1], parts[2]);
        let path = format!("poms/{name}-{version}.pom");
        paths.insert(coordinate.clone(), json!(path));
        inputs.push((path, source.clone()));
        let _ = write!(verification, "<component group=\"g\" name=\"{name}\" version=\"{version}\"><artifact name=\"{name}-{version}.pom\"><sha256 value=\"{}\"/></artifact><artifact name=\"{name}-{version}.jar\"><sha256 value=\"{}\"/></artifact></component>", hex::encode(Sha256::digest(source.as_bytes())), "ab".repeat(32));
    }
    verification += "</components></verification-metadata>";
    inputs.push(("gradle/verification-metadata.xml".to_owned(), verification));
    let mut extra = json!({"pom_metadata": paths});
    extra["configuration_attributes"] = attributes;
    selection_with_inputs(
        &[],
        requirements,
        &extra,
        &inputs
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect::<Vec<_>>(),
    )
}

fn inheritance_fixture() -> Vec<(String, String)> {
    vec![
        pom("parent", "1", r"
<properties><selected.version>1</selected.version></properties>
<dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>${selected.version}</version><scope>runtime</scope></dependency></dependencies></dependencyManagement>
<dependencies><dependency><groupId>g</groupId><artifactId>inherited</artifactId><version>1</version></dependency></dependencies>"),
        pom("bom-first", "1", "<packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>2</version></dependency><dependency><groupId>g</groupId><artifactId>extra</artifactId><version>7</version></dependency></dependencies></dependencyManagement>"),
        pom("bom-second", "1", "<packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>9</version></dependency></dependencies></dependencyManagement>"),
        pom("app", "1", r"
<parent><groupId>g</groupId><artifactId>parent</artifactId><version>1</version><relativePath>ignored.xml</relativePath></parent>
<properties><selected.version>3</selected.version></properties>
<dependencyManagement><dependencies>
<dependency><groupId>g</groupId><artifactId>shared</artifactId><version>4</version></dependency>
<dependency><groupId>g</groupId><artifactId>bom-first</artifactId><version>1</version><scope>import</scope></dependency>
<dependency><groupId>g</groupId><artifactId>bom-second</artifactId><version>1</version><scope>import</scope></dependency>
</dependencies></dependencyManagement>
<dependencies>
<dependency><groupId>g</groupId><artifactId>shared</artifactId></dependency>
<dependency><groupId>g</groupId><artifactId>extra</artifactId></dependency>
<dependency><groupId>g</groupId><artifactId>runtime-only</artifactId><version>1</version><scope>runtime</scope></dependency>
<dependency><groupId>g</groupId><artifactId>not-published</artifactId><version>1</version><scope>provided</scope></dependency>
<dependency><groupId>g</groupId><artifactId>optional</artifactId><version>1</version><optional>true</optional></dependency>
</dependencies>"),
        pom("shared", "4", ""), pom("extra", "7", ""), pom("inherited", "1", ""), pom("runtime-only", "1", ""),
    ]
}

#[test]
fn pom_inheritance_imports_and_scope_views_drive_production_selection() {
    for (usage, expected) in [
        (
            "java-api",
            vec!["g:app:1", "g:extra:7", "g:inherited:1", "g:shared:4"],
        ),
        (
            "java-runtime",
            vec![
                "g:app:1",
                "g:extra:7",
                "g:inherited:1",
                "g:runtime-only:1",
                "g:shared:4",
            ],
        ),
    ] {
        let result = resolve(
            &inheritance_fixture(),
            &json!({"selected": ["g:app:1"]}),
            json!({"selected": {"org.gradle.usage": usage}}),
        )
        .unwrap();
        assert_eq!(coordinates(&result), expected);
        for target in result["targets"].as_array().unwrap() {
            let paths = target["attrs"]["_affected_srcs"].as_array().unwrap();
            assert!(paths.contains(&json!("poms/parent-1.pom")));
            assert!(paths.contains(&json!("poms/bom-first-1.pom")));
            assert!(paths.contains(&json!("poms/bom-second-1.pom")));
        }
    }
}

#[test]
fn child_properties_override_parent_management_but_not_imported_bom_properties() {
    let poms = [
        pom("parent", "1", "<properties><v>1</v></properties><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>${v}</version></dependency></dependencies></dependencyManagement>"),
        pom("app", "1", "<parent><groupId>g</groupId><artifactId>parent</artifactId><version>1</version></parent><properties><v>3</v></properties><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId></dependency></dependencies>"),
        pom("shared", "3", ""),
    ];
    let result = resolve(
        &poms,
        &json!({"runtime": ["g:app:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:app:1", "g:shared:3"]);
    let poms = [
        pom("bom", "1", "<properties><v>2</v></properties><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>${v}</version></dependency></dependencies></dependencyManagement>"),
        pom("app", "1", "<properties><v>3</v></properties><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>bom</artifactId><version>1</version><scope>import</scope></dependency></dependencies></dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId></dependency></dependencies>"),
        pom("shared", "2", ""),
    ];
    let result = resolve(
        &poms,
        &json!({"runtime": ["g:app:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:app:1", "g:shared:2"]);
}

#[test]
fn pom_platform_constraints_do_not_leak_from_library_consumption() {
    let poms = [
        pom("bom", "1", "<packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>2</version><scope>test</scope></dependency></dependencies></dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>ordinary</artifactId><version>1</version></dependency></dependencies>"),
        pom("shared", "1", ""), pom("shared", "2", ""), pom("ordinary", "1", ""),
    ];
    let platform = json!({"group": "g", "module": "bom", "version": {"requires": "1"}, "attributes": {"org.gradle.category": "platform"}});
    let result = resolve(
        &poms,
        &json!({"runtime": [platform, "g:shared:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:bom:1", "g:shared:2"]);
    assert!(result["targets"]
        .as_array()
        .unwrap()
        .iter()
        .any(|target| target["attrs"]["module"] == "bom" && target["attrs"]["file"] == ""));
    let result = resolve(
        &poms,
        &json!({"runtime": ["g:bom:1", "g:shared:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(
        coordinates(&result),
        ["g:bom:1", "g:ordinary:1", "g:shared:1"]
    );
}

#[test]
fn pom_exclusions_are_path_scoped_and_an_unexcluded_path_remains_reachable() {
    let poms = [
        pom("app", "1", "<dependencies><dependency><groupId>g</groupId><artifactId>container</artifactId><version>1</version><exclusions><exclusion><groupId>g</groupId><artifactId>hidden</artifactId></exclusion></exclusions></dependency></dependencies>"),
        pom("alternate", "1", "<dependencies><dependency><groupId>g</groupId><artifactId>container</artifactId><version>1</version></dependency></dependencies>"),
        pom("container", "1", "<dependencies><dependency><groupId>g</groupId><artifactId>hidden</artifactId><version>1</version></dependency></dependencies>"),
        pom("hidden", "1", ""),
    ];
    let result = resolve(
        &poms,
        &json!({"runtime": ["g:app:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:app:1", "g:container:1"]);
    let result = resolve(
        &poms,
        &json!({"runtime": ["g:app:1", "g:alternate:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(
        coordinates(&result),
        ["g:alternate:1", "g:app:1", "g:container:1", "g:hidden:1"]
    );
}

#[test]
fn partial_pom_exclusions_default_missing_fields_to_wildcards() {
    for exclusion in ["<artifactId>hidden</artifactId>", "<groupId>g</groupId>"] {
        let poms = [
            pom("app", "1", &format!("<dependencies><dependency><groupId>g</groupId><artifactId>container</artifactId><version>1</version><exclusions><exclusion>{exclusion}</exclusion></exclusions></dependency></dependencies>")),
            pom("container", "1", "<dependencies><dependency><groupId>g</groupId><artifactId>hidden</artifactId><version>1</version></dependency></dependencies>"),
            pom("hidden", "1", ""),
        ];
        let result = resolve(
            &poms,
            &json!({"runtime": ["g:app:1"]}),
            json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
        )
        .unwrap();
        assert_eq!(coordinates(&result), ["g:app:1", "g:container:1"]);
    }
}

#[test]
fn excluded_platform_constraints_do_not_upgrade_an_unexcluded_library() {
    let poms = [
        pom("bom", "1", "<packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>2</version></dependency></dependencies></dependencyManagement>"),
        pom("shared", "1", ""), pom("shared", "2", ""),
    ];
    let platform = json!({"group": "g", "module": "bom", "version": {"requires": "1"}, "attributes": {"org.gradle.category": "platform"}, "excludes": [{"group": "g", "module": "shared"}]});
    let result = resolve(
        &poms,
        &json!({"runtime": [platform, "g:shared:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:bom:1", "g:shared:1"]);
}

#[test]
fn pom_comments_preserve_property_text() {
    let poms = [
        pom("app", "1", "<properties><v>1<!-- split -->2</v></properties><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>${v}</version></dependency></dependencies>"),
        pom("shared", "1", ""), pom("shared", "12", ""),
    ];
    let result = resolve(
        &poms,
        &json!({"runtime": ["g:app:1"]}),
        json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:app:1", "g:shared:12"]);
}

#[test]
fn pom_native_xml_entities_and_cdata_are_decoded_before_selection() {
    for version in ["1&#50;", "<![CDATA[12]]>"] {
        let poms = [
            pom("app", "1", &format!("<properties><v>{version}</v></properties><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>${{v}}</version></dependency></dependencies>")),
            pom("shared", "12", ""),
        ];
        let result = resolve(
            &poms,
            &json!({"runtime": ["g:app:1"]}),
            json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
        )
        .unwrap();
        assert_eq!(coordinates(&result), ["g:app:1", "g:shared:12"]);
    }
}

#[test]
fn pom_property_expansion_is_bounded_before_replacement() {
    for property in ["1".repeat(65537), "${v}${v}".to_owned()] {
        let poms = [pom("app", "1", &format!("<properties><v>{property}</v></properties><dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>${{v}}</version></dependency></dependencies>"))];
        let error = resolve(
            &poms,
            &json!({"runtime": ["g:app:1"]}),
            json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
        )
        .unwrap_err();
        assert!(error.contains("gradle_pom_limit"), "{error}");
    }
}

fn profile_fixture(absence: bool) -> Vec<(String, String)> {
    let activation = if absence {
        "<property><name>!anything</name><value>ignored</value></property><jdk>999</jdk>"
    } else {
        "<property><name>anything</name></property>"
    };
    vec![
        pom(
            "app",
            "1",
            &format!(
                r"
<properties><v>1</v></properties>
<dependencies><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>${{v}}</version></dependency><dependency><groupId>g</groupId><artifactId>managed</artifactId></dependency></dependencies>
<profiles>
<profile><activation><activeByDefault>true</activeByDefault></activation><properties><v>2</v></properties><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>managed</artifactId><version>2</version></dependency></dependencies></dependencyManagement></profile>
<profile><activation>{activation}</activation><properties><v>3</v></properties><dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>managed</artifactId><version>3</version></dependency></dependencies></dependencyManagement><dependencies><dependency><groupId>g</groupId><artifactId>extra</artifactId><version>1</version></dependency><dependency><groupId>g</groupId><artifactId>shared</artifactId><version>4</version></dependency></dependencies></profile>
<profile><activation><jdk>[1,)</jdk><os><name>Linux</name></os><file><exists>build.gradle</exists></file></activation><dependencies><dependency><groupId>g</groupId><artifactId>inactive</artifactId><version>1</version></dependency></dependencies></profile>
</profiles>"
            ),
        ),
        pom("shared", "2", ""),
        pom("shared", "4", ""),
        pom("managed", "2", ""),
        pom("managed", "3", ""),
        pom("extra", "1", ""),
    ]
}

#[test]
fn pom_profiles_follow_gradle_activation_precedence_and_merge_rules() {
    for (absence, expected) in [
        (false, vec!["g:app:1", "g:managed:2", "g:shared:2"]),
        (
            true,
            vec!["g:app:1", "g:extra:1", "g:managed:3", "g:shared:4"],
        ),
    ] {
        let result = resolve(
            &profile_fixture(absence),
            &json!({"runtime": ["g:app:1"]}),
            json!({"runtime": {"org.gradle.usage": "java-runtime"}}),
        )
        .unwrap();
        assert_eq!(coordinates(&result), expected);
    }
}

#[test]
#[ignore = "requires Gradle; set STRUO_TEST_GRADLE to its executable"]
fn native_gradle_matches_pom_profile_activation_and_dependency_overrides() {
    for (absence, expected) in [
        (false, "['app-1.jar', 'managed-2.jar', 'shared-2.jar']"),
        (
            true,
            "['app-1.jar', 'extra-1.jar', 'managed-3.jar', 'shared-4.jar']",
        ),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        for (coordinate, source) in profile_fixture(absence) {
            let parts = coordinate.split(':').collect::<Vec<_>>();
            let (name, version) = (parts[1], parts[2]);
            let directory = root.join(format!("repo/g/{name}/{version}"));
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join(format!("{name}-{version}.pom")), source).unwrap();
            std::fs::write(directory.join(format!("{name}-{version}.jar")), []).unwrap();
        }
        std::fs::write(
            root.join("settings.gradle"),
            "rootProject.name = 'profiles'",
        )
        .unwrap();
        std::fs::write(root.join("build.gradle"), format!(r"
plugins {{ id 'java' }}
repositories {{ maven {{ url = uri('repo'); metadataSources {{ mavenPom() }} }} }}
dependencies {{ implementation 'g:app:1' }}
tasks.register('verify') {{ doLast {{ assert configurations.runtimeClasspath.files*.name.sort() == {expected} }} }}
")).unwrap();
        let output = std::process::Command::new(
            std::env::var("STRUO_TEST_GRADLE").unwrap_or_else(|_| "gradle".to_owned()),
        )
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
}

#[test]
#[ignore = "requires Gradle; set STRUO_TEST_GRADLE to its executable"]
fn native_gradle_matches_pom_inheritance_imports_scopes_and_lock_bytes() {
    let mut poms = inheritance_fixture();
    poms.extend([pom("shared", "1", ""), pom("shared", "2", "")]);
    let mut updates = serde_json::Map::new();
    for (configuration, usage, requirements) in [
        ("compile", "java-api", json!(["g:app:1"])),
        ("runtime", "java-runtime", json!(["g:app:1"])),
        (
            "aligned",
            "java-runtime",
            json!([
                {"group": "g", "module": "bom-first", "version": {"requires": "1"}, "attributes": {"org.gradle.category": "platform"}}, "g:shared:1"
            ]),
        ),
    ] {
        let result = resolve(
            &poms,
            &json!({configuration: requirements}),
            json!({configuration: {"org.gradle.usage": usage}}),
        )
        .unwrap();
        updates.insert(configuration.to_owned(), json!(coordinates(&result)));
    }
    let lock = eval(&format!(
        "gradle_lockfile_encode(None, json_decode({}))",
        Value::from(Value::Object(updates).to_string())
    ))
    .unwrap()["output"]
        .as_str()
        .unwrap()
        .to_owned();
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    for (coordinate, source) in &poms {
        let parts = coordinate.split(':').collect::<Vec<_>>();
        let (name, version) = (parts[1], parts[2]);
        let directory = root.join(format!("repo/g/{name}/{version}"));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(format!("{name}-{version}.pom")), source).unwrap();
        std::fs::write(directory.join(format!("{name}-{version}.jar")), []).unwrap();
    }
    std::fs::write(
        root.join("settings.gradle"),
        "rootProject.name = 'pom-selection'\n",
    )
    .unwrap();
    std::fs::write(root.join("gradle.lockfile"), &lock).unwrap();
    std::fs::write(root.join("build.gradle"), r"
plugins { id 'java-base' }
repositories { maven { url = uri('repo'); metadataSources { mavenPom() } } }
configurations {
    compile { attributes { attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_API)) } }
    runtime { attributes { attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_RUNTIME)) } }
    aligned { attributes { attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_RUNTIME)) } }
}
dependencyLocking { lockAllConfigurations(); lockMode = LockMode.STRICT }
dependencies {
    compile 'g:app:1'; runtime 'g:app:1'
    aligned platform('g:bom-first:1'); aligned 'g:shared:1'
}
tasks.register('verify') { doLast {
    assert configurations.compile.files*.name.sort() == ['app-1.jar', 'extra-7.jar', 'inherited-1.jar', 'shared-4.jar']
    assert configurations.runtime.files*.name.sort() == ['app-1.jar', 'extra-7.jar', 'inherited-1.jar', 'runtime-only-1.jar', 'shared-4.jar']
    assert configurations.aligned.files*.name == ['shared-2.jar']
} }
").unwrap();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap_or_else(|_| "gradle".to_owned());
    for write in [false, true] {
        let mut command = std::process::Command::new(&gradle);
        command
            .current_dir(root)
            .env("GRADLE_USER_HOME", root.join("gradle-home"))
            .args(["--offline", "--no-daemon", "--console=plain", "verify"]);
        if write {
            command.arg("--write-locks");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(root.join("gradle.lockfile")).unwrap(),
            lock
        );
    }
}
