use std::path::Path;

use struo_frontend::built_in_target_kind_schemas_result;

#[test]
fn every_builtin_target_kind_has_a_public_reference_page() {
    let reference =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/priv/docs/reference/prelude");
    let schemas = built_in_target_kind_schemas_result().unwrap();
    let missing = schemas
        .iter()
        .filter(|schema| !reference.join(format!("{}.md", schema.kind)).is_file())
        .map(|schema| schema.kind.as_str())
        .collect::<Vec<_>>();

    assert!(
        missing.is_empty(),
        "target kinds without documentation: {missing:?}"
    );
}

/// Guide pages show the code of an example. CI builds the example, so a page
/// that repeats it line by line, at any indentation, keeps working too.
#[test]
fn guides_show_the_code_of_the_examples_they_are_based_on() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let trimmed = |text: &str| {
        text.lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned()
    };
    for (page, example) in [
        ("guide/graph/android.md", "android-binary-minimal"),
        ("guide/graph/apple.md", "apple-application-macos"),
        ("guide/graph/apple.md", "apple-application-minimal"),
        ("guide/graph/apple/linux.md", "apple-application-linux"),
        ("guide/graph/blood.md", "blood-workspace-native-project"),
        ("guide/graph/c.md", "c-library-minimal"),
        ("guide/graph/containers.md", "oci-image-minimal"),
        ("guide/graph/kotlin.md", "kotlin-jvm-binary-minimal"),
        (
            "reference/prelude/system_dependency.md",
            "system-dependency-minimal",
        ),
        ("reference/prelude/go_binary.md", "go-binary-minimal"),
    ] {
        let text = std::fs::read_to_string(root.join("../../web/priv/docs").join(page)).unwrap();
        let text = trimmed(&text);
        let directory = root.join("prelude/examples").join(example);
        let mut files = 0;
        for entry in walkdir::WalkDir::new(&directory) {
            let entry = entry.unwrap();
            if entry.file_type().is_file() {
                files += 1;
                let code = trimmed(&std::fs::read_to_string(entry.path()).unwrap());
                assert!(
                    text.contains(&code),
                    "{page} does not show `{}` of the example {example}",
                    entry.path().strip_prefix(&directory).unwrap().display()
                );
            }
        }
        assert!(files > 0, "example {example} has no files");
    }
}
