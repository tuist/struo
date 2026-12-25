use std::fs;

use struo_frontend::analysis::{AnalysisEngine, AnalysisOptions, DeclaredAction};
use tempfile::TempDir;

fn fixture(backend: &str, extra: &str) -> TempDir {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join("lib.rs"), "pub fn value() -> u32 { 17 }\n").unwrap();
    fs::write(
        root.path().join("struo.star"),
        format!(
            "rust_library(name = 'lib', srcs = ['lib.rs'], crate_root = 'lib.rs', codegen_backend = '{backend}', {extra})\n"
        ),
    )
    .unwrap();
    root
}

fn compile(root: &std::path::Path, local_execution_state: bool) -> anyhow::Result<DeclaredAction> {
    let target = struo_frontend::load_graph_workspace(root)
        .unwrap()
        .into_iter()
        .find(|target| target.label.id == "lib")
        .unwrap();
    let result = AnalysisEngine::for_workspace_with_options(
        root,
        AnalysisOptions {
            local_execution_state: if local_execution_state {
                struo_frontend::analysis::LocalStateUse::Always
            } else {
                struo_frontend::analysis::LocalStateUse::Never
            },
            ..AnalysisOptions::default()
        },
    )?
    .analyze_target(&target, root, &[])?;
    Ok(result
        .actions
        .into_iter()
        .find(|action| action.identifier.as_deref() == Some("lib:rustc"))
        .unwrap())
}

#[test]
fn external_backend_is_explicit_and_its_bytes_partition_compiler_identity() {
    let root = fixture("plugin.so", "");
    let plugin = root.path().join("plugin.so");
    fs::write(&plugin, "first backend build").unwrap();
    let first = compile(root.path(), true).unwrap();
    assert!(first
        .argv
        .iter()
        .any(|arg| arg == &format!("-Zcodegen-backend={}", plugin.display())));
    assert_eq!(first.env.get("RUSTC_BOOTSTRAP").unwrap(), "1");
    assert!(first.local_state.is_none());

    fs::write(&plugin, "a different backend build").unwrap();
    let changed = compile(root.path(), true).unwrap();
    assert_ne!(first.toolchain_identity, changed.toolchain_identity);

    let llvm = fixture("llvm", "");
    let stateless = compile(llvm.path(), false).unwrap();
    assert!(!stateless
        .argv
        .iter()
        .any(|arg| arg.starts_with("-Zcodegen-backend")));
    assert!(!stateless.env.contains_key("RUSTC_BOOTSTRAP"));
    assert!(stateless.local_state.is_none());

    let default = compile(llvm.path(), true).unwrap();
    assert!(!default
        .argv
        .iter()
        .any(|arg| arg.starts_with("-Zcodegen-backend")));
    assert_ne!(
        default.env.get("RUSTC_BOOTSTRAP").map(String::as_str),
        Some("1")
    );
    assert!(default.local_state.is_some());
}

#[test]
fn external_backend_rejects_missing_plugins_coverage_and_lto() {
    for (extra, code) in [
        ("", "rust.codegen_backend_missing"),
        ("coverage = True", "rust.codegen_backend_coverage"),
        ("rustc_flags = ['-Clto=thin']", "rust.codegen_backend_lto"),
    ] {
        let root = fixture("absent.so", extra);
        let error = compile(root.path(), true).unwrap_err();
        let failure = struo_frontend::analysis::AnalysisFailure::find(&error).unwrap();
        assert_eq!(failure.diagnostic.code, code);
    }
}
