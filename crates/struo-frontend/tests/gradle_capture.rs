use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use struo_frontend::analysis::{globals_for_prelude, with_active_store, AnalysisStore};

fn capture(
    root: &Path,
    text_paths: &[&str],
    paths: &[&str],
) -> (AnalysisStore, Result<Value, String>) {
    let source = format!(
        "{}\ndef _gradle_dsl_fail(path, detail):\n    fail('gradle_dsl_unsupported: ' + path + ': ' + detail)\nresult = _gradle_capture_inputs({}, {}, package = 'app')\n",
        include_str!("../prelude/gradle_capture.star"),
        json!(text_paths),
        json!(paths),
    );
    with_active_store(
        AnalysisStore::new(
            root.to_owned(),
            "app".into(),
            ".struo/out/app/gradle".into(),
        ),
        || {
            Module::with_temp_heap(|module| {
                let ast = AstModule::parse("capture.star", source, &Dialect::Standard)
                    .map_err(|error| error.to_string())?;
                Evaluator::new(&module)
                    .eval_module(ast, &globals_for_prelude())
                    .map_err(|error| format!("{error:#}"))?;
                serde_json::from_str(&module.get("result").unwrap().to_json().unwrap())
                    .map_err(|error| error.to_string())
            })
        },
    )
}

#[test]
fn gradle_capture_keeps_binary_inventory_out_of_evaluated_text() {
    let root = tempfile::tempdir().unwrap();
    let app = root.path().join("app");
    std::fs::create_dir_all(app.join("src/main/res/raw")).unwrap();
    let script = "plugins { id 'java' }";
    let resource = [0xff, 0x00, 0xfe, 0x13];
    std::fs::write(app.join("build.gradle"), script).unwrap();
    std::fs::write(app.join("src/main/res/raw/data.bin"), resource).unwrap();
    let (store, result) = capture(
        root.path(),
        &["build.gradle"],
        &["src/main/res/raw/data.bin"],
    );
    let result = result.unwrap();
    assert_eq!(result["files"], json!({"build.gradle":script}));
    assert_eq!(result["inventory"].as_array().unwrap().len(), 2);
    assert_eq!(
        result["inventory"][1],
        json!({"path":"src/main/res/raw/data.bin", "sha256":hex::encode(Sha256::digest(resource)), "size":4, "symlink":""})
    );
    assert!(store.actions.is_empty());
    assert!(store.observations.is_complete());

    std::fs::write(app.join("src/main/res/raw/data.bin"), [0x01, 0x02]).unwrap();
    let (_, changed) = capture(
        root.path(),
        &["build.gradle"],
        &["src/main/res/raw/data.bin"],
    );
    let changed = changed.unwrap();
    assert_ne!(
        changed["inventory"][1]["sha256"],
        result["inventory"][1]["sha256"]
    );
    assert_eq!(changed["inventory"][1]["size"], 2);

    let (_, invalid_text) = capture(root.path(), &["src/main/res/raw/data.bin"], &[]);
    assert!(invalid_text.is_ok());
    std::fs::write(app.join("src/main/res/raw/data.bin"), resource).unwrap();
    let (_, invalid_text) = capture(root.path(), &["src/main/res/raw/data.bin"], &[]);
    assert!(invalid_text.unwrap_err().contains("UTF-8"));

    std::fs::remove_file(app.join("src/main/res/raw/data.bin")).unwrap();
    let (missing_store, missing) = capture(root.path(), &[], &["src/main/res/raw/data.bin"]);
    assert!(missing.unwrap_err().contains("missing"));
    let observed = serde_json::to_string(&missing_store.observations).unwrap();
    assert!(observed.contains("src/main/res/raw/data.bin"));
    assert!(observed.contains("false"));
}

#[test]
#[cfg(unix)]
fn gradle_capture_tracks_contained_symlinks_and_rejects_escaping_paths() {
    let root = tempfile::tempdir().unwrap();
    let app = root.path().join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("contents.bin"), [0xff, 0xfe]).unwrap();
    std::os::unix::fs::symlink("contents.bin", app.join("linked.bin")).unwrap();
    let (_, result) = capture(root.path(), &[], &["linked.bin"]);
    assert_eq!(result.unwrap()["inventory"][0]["symlink"], "contents.bin");
    std::fs::write(root.path().join("outside.bin"), "outside").unwrap();
    std::os::unix::fs::symlink("../outside.bin", app.join("escape.bin")).unwrap();
    let (_, escaping) = capture(root.path(), &[], &["escape.bin"]);
    assert!(escaping.unwrap_err().contains("outside its owning package"));
    for path in [
        "/absolute",
        "../outside.bin",
        "a/../contents.bin",
        "./contents.bin",
    ] {
        let (_, result) = capture(root.path(), &[], &[path]);
        assert!(result.unwrap_err().contains("package-relative"), "{path}");
    }
}
