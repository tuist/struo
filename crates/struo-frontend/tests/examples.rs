//! Integration tests that materialize every bundled `TargetKindExample` and
//! load it as a real workspace. This is the rot-prevention invariant
//! the doc-less foundation depends on: if a target kind schema changes in a
//! way that breaks one of the starter examples, this test fails and
//! the example has to be updated alongside the target kind.
//!
//! Scope: this test performs the cheap parse and diagnostic checks that can
//! run anywhere. The portable executable starter matrix runs through
//! `mise run examples:verify-portable`. Platform-specific starters remain
//! covered by their dedicated toolchain setup and action tests.

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroUsize;
use std::path::Path;
#[cfg(target_os = "macos")]
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(unix)]
use serde_json::json;
#[cfg(unix)]
use struo_frontend::analysis::{AnalysisEngine, AnalysisResult};
use struo_frontend::{
    built_in_target_kind_schemas_result, load_target_kind_example, validate_workspace,
    TargetKindExample, TargetKindSchema,
};
#[cfg(unix)]
use struo_frontend::{AttrValue, GraphTarget};
use tempfile::TempDir;

fn main() -> std::process::ExitCode {
    use clap::{CommandFactory, FromArgMatches};

    if let Some(code) = struo_foundation::maybe_run_read_only_helper() {
        return std::process::ExitCode::from(u8::try_from(code).unwrap_or(126));
    }

    #[cfg(target_os = "macos")]
    if let Some(code) = run_isolated_swift_fixture() {
        return code;
    }

    macro_rules! cases {
        ($($case:ident),* $(,)?) => {
            vec![$(libtest_mimic::Trial::test(stringify!($case), || {
                $case();
                Ok(())
            })),*]
        };
    }
    let mut matches = libtest_mimic::Arguments::command()
        .mut_arg("filter", |arg| {
            arg.num_args(0..).action(clap::ArgAction::Append)
        })
        .get_matches();
    let filters = matches
        .remove_many::<String>("filter")
        .map_or_default(Iterator::collect::<Vec<_>>);
    let mut arguments =
        libtest_mimic::Arguments::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    let tests = cases![
        read_only_helper_dispatches_before_the_test_harness,
        example_harness_preserves_filter_unions_and_skip,
        every_schema_example_materializes,
        every_schema_example_loads_without_diagnostics,
        linux_apple_starter_loads_native_device_targets_without_diagnostics,
        every_schema_example_carries_meta,
        every_impl_backed_target_kind_has_a_schema_example,
        cargo_native_project_loads_without_a_struo_manifest,
        native_mobile_shared_code_example_wires_cross_platform_apps,
    ];
    #[cfg(unix)]
    let tests = {
        let mut tests = tests;
        tests.extend(cases![
            read_only_helper_preserves_program_output_and_exit_status,
            go_native_project_loads_through_a_symlinked_workspace_path,
            mix_native_project_lints_in_the_development_environment,
            native_mobile_shared_code_example_declares_android_native_packaging_actions,
        ]);
        tests
    };
    #[cfg(target_os = "macos")]
    let tests = {
        let mut tests = tests;
        tests.extend(cases![
            xcode_asset_symbols_setting_preserves_catalog_compilation,
            swift_package_configuration_resolves_only_the_workspace_alias,
            swift_package_native_project_loads_without_a_struo_manifest,
            swift_package_workspace_keeps_all_targets_of_a_library_product,
            swift_package_workspace_includes_symbolic_link_sources,
            swift_package_workspace_respects_declared_source_subdirectories,
            swift_package_workspace_enables_default_package_traits,
            swift_package_workspace_lowers_executable_products_to_applications,
            swift_package_workspace_links_the_cxx_runtime_for_cxx_targets,
            swift_package_workspace_preserves_root_c_target_modulemaps,
            swift_package_native_project_lowers_remote_packages_directly,
            swift_package_native_project_resolves_a_pin_the_manifest_no_longer_allows,
        ]);
        tests
    };
    arguments.skip = tests
        .iter()
        .filter(|test| {
            let matches = |filter: &str| {
                if arguments.exact {
                    test.name() == filter
                } else {
                    test.name().contains(filter)
                }
            };
            (!filters.is_empty() && !filters.iter().any(|filter| matches(filter)))
                || arguments.skip.iter().any(|filter| matches(filter))
        })
        .map(|test| test.name().to_owned())
        .collect();
    arguments.exact = true;
    libtest_mimic::run(&arguments, tests).exit_code()
}

fn example_harness_preserves_filter_unions_and_skip() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--list",
            "--exact",
            "every_schema_example_materializes",
            "every_schema_example_carries_meta",
            "--skip",
            "every_schema_example_materializes",
            "--test-threads",
            "1",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "every_schema_example_carries_meta: test"
    );
    let all = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .output()
        .unwrap();
    assert!(all.status.success());
    let total = String::from_utf8(all.stdout).unwrap().lines().count();
    let selected = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "read_only_helper_dispatches_before_the_test_harness",
        ])
        .output()
        .unwrap();
    assert!(selected.status.success(), "{selected:?}");
    assert!(String::from_utf8(selected.stdout)
        .unwrap()
        .contains(&format!("{} filtered out", total - 1)));
}

#[cfg(unix)]
fn read_only_helper_preserves_program_output_and_exit_status() {
    let root = TempDir::new().unwrap();
    let spec = root.path().join("spec.json");
    fs::write(
        &spec,
        serde_json::to_vec(&json!({
            "scratch": root.path(), "program": "/bin/sh",
            "args": ["-c", "printf helper-marker; exit 37"], "env": {},
        }))
        .unwrap(),
    )
    .unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("__struo-original-path-read-only")
        .arg(spec)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(37), "{output:?}");
    assert_eq!(output.stdout, b"helper-marker");
}

fn read_only_helper_dispatches_before_the_test_harness() {
    let root = TempDir::new().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["__struo-original-path-read-only"])
        .arg(root.path().join("missing-spec.json"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(126), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("read-only confinement failed"));
    assert!(output.stdout.is_empty());
}

fn every_schema_example_materializes() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    let mut examples = 0;
    for schema in &schemas {
        for example in &schema.examples {
            examples += 1;
            load_target_kind_example(schema, &example.slug).unwrap_or_else(|err| {
                panic!(
                    "example `{}` (target kind `{}`) failed to materialize: {err}",
                    example.slug, schema.kind
                )
            });
        }
    }
    assert!(examples > 0, "no bundled examples found");
}

#[cfg(target_os = "macos")]
#[derive(serde::Deserialize)]
struct ExampleTarget {
    id: String,
    kind: String,
    deps: Vec<String>,
    srcs: Option<Vec<String>>,
    attrs: Option<BTreeMap<String, AttrValue>>,
}

#[cfg(target_os = "macos")]
fn swift_package_home() -> TempDir {
    // Foundation abbreviates even canonical system temp paths to /var or /tmp,
    // which the native configuration probe rejects as aliases.
    TempDir::new_in("/Users/Shared").expect("temporary Swift package home")
}

#[cfg(target_os = "macos")]
fn isolate_swift_package_home<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command
        .env("HOME", home)
        .env("CFFIXED_USER_HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env_remove("SWIFTPM_MIRROR_CONFIG")
}

#[cfg(target_os = "macos")]
fn run_isolated_swift_fixture() -> Option<std::process::ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.to_str()? != "--isolated-swift-fixture" {
        return None;
    }
    let args = args.collect::<Vec<_>>();
    match args.as_slice() {
        [case] if case == "workspace-alias" => check_swift_package_workspace_alias(),
        [case, root, slug, kind, entrypoint] if case == "schema-example" => {
            let entrypoint = entrypoint.to_str().expect("example entrypoint");
            check_example_graph(
                Path::new(root),
                slug.to_str().expect("example slug"),
                kind.to_str().expect("example target kind"),
                (!entrypoint.is_empty()).then_some(entrypoint),
            );
        }
        _ => panic!("unknown isolated Swift fixture: {args:?}"),
    }
    Some(std::process::ExitCode::SUCCESS)
}

#[cfg(target_os = "macos")]
fn run_with_isolated_swift_package_home(args: &[&std::ffi::OsStr]) {
    let home = swift_package_home();
    let mut command = Command::new(std::env::current_exe().expect("example test executable"));
    let output = isolate_swift_package_home(&mut command, home.path())
        .arg("--isolated-swift-fixture")
        .args(args)
        .output()
        .expect("run example test with isolated Swift package configuration");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct ExampleProjection<'a> {
    srcs: bool,
    attrs: &'a [&'a str],
}

#[cfg(target_os = "macos")]
fn build_deferred_example(
    root: &Path,
    build_target: &str,
    check_lockfiles: impl FnOnce(&Path),
) -> Vec<ExampleTarget> {
    build_deferred_example_projected(
        root,
        build_target,
        ExampleProjection::default(),
        check_lockfiles,
    )
}

#[cfg(target_os = "macos")]
fn build_deferred_example_projected(
    root: &Path,
    build_target: &str,
    projection: ExampleProjection<'_>,
    check_lockfiles: impl FnOnce(&Path),
) -> Vec<ExampleTarget> {
    #[derive(serde::Deserialize)]
    struct Inventory {
        complete: bool,
        targets: Vec<ExampleTarget>,
    }
    #[derive(serde::Deserialize)]
    struct Record {
        graph_inventory: Inventory,
    }
    let executable = std::env::var_os("STRUO_EXAMPLE_BIN")
        .or_else(|| option_env!("CARGO_BIN_EXE_struo").map(Into::into))
        .expect("set STRUO_EXAMPLE_BIN to the Struo executable built from this checkout");
    let mut command = Command::new(executable);
    command.arg("-C").arg(root).args([
        "--format",
        "json",
        "build",
        build_target,
        "--graph-inventory",
    ]);
    if projection.srcs {
        command.arg("--graph-inventory-srcs");
    }
    for key in projection.attrs {
        command.args(["--graph-inventory-attr", key]);
    }
    let home = swift_package_home();
    let output = isolate_swift_package_home(&mut command, home.path())
        .env("STRUO_CHANGE_TRACKER", "0")
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .expect("execute Struo for deferred example");
    assert!(
        output.status.success(),
        "struo build {build_target} failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let record: Record =
        serde_json::from_slice(&output.stdout).expect("decode same-invocation target inventory");
    let Inventory { complete, targets } = record.graph_inventory;
    assert!(complete && targets.iter().any(|target| target.id == build_target));
    for target in &targets {
        assert!(
            !projection.srcs || target.srcs.is_some(),
            "missing sources for {}",
            target.id
        );
        assert!(
            projection.attrs.is_empty() || target.attrs.is_some(),
            "missing attributes for {}",
            target.id
        );
    }
    check_lockfiles(root);
    targets
}

fn every_schema_example_loads_without_diagnostics() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    let examples = schemas
        .iter()
        .flat_map(|schema| schema.examples.iter().map(move |example| (schema, example)))
        // Platform-specific starters (for example an Xcode project whose
        // resolver probes Xcode without committed facts) only load
        // where their toolchain exists. They still materialize and carry
        // meta everywhere; their resolution is covered on the platforms
        // they name.
        .filter(|(_, example)| {
            example.platforms.is_empty()
                || example
                    .platforms
                    .iter()
                    .any(|platform| platform == std::env::consts::OS)
        })
        .collect::<Vec<_>>();
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    std::thread::scope(|scope| {
        let handles = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    while let Some((schema, example)) =
                        examples.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        check_schema_example(schema, example);
                    }
                })
            })
            .collect::<Vec<_>>();
        for handle in handles {
            if let Err(panic) = handle.join() {
                std::panic::resume_unwind(panic);
            }
        }
    });
}

fn check_schema_example(schema: &TargetKindSchema, example: &TargetKindExample) {
    let bundle = load_target_kind_example(schema, &example.slug).unwrap_or_else(|err| {
        panic!(
            "example `{}` (target kind `{}`) failed to materialize: {err}",
            example.slug, schema.kind
        )
    });
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().canonicalize().expect("canonical tempdir");
    materialize(&root, &bundle);
    #[cfg(target_os = "macos")]
    if bundle.files.iter().any(|file| {
        Path::new(&file.path).file_name() == Some("Package.swift".as_ref())
            || (file.path.ends_with("/project.pbxproj")
                && (file.contents.contains("XCRemoteSwiftPackageReference")
                    || file.contents.contains("XCLocalSwiftPackageReference")))
    }) {
        run_with_isolated_swift_package_home(&[
            "schema-example".as_ref(),
            root.as_os_str(),
            example.slug.as_ref(),
            schema.kind.as_ref(),
            example.entrypoint.as_deref().unwrap_or_default().as_ref(),
        ]);
        return;
    }
    check_example_graph(
        &root,
        &example.slug,
        &schema.kind,
        example.entrypoint.as_deref(),
    );
}

fn check_example_graph(root: &Path, slug: &str, kind: &str, entrypoint: Option<&str>) {
    let graph = struo_frontend::load_graph_workspace(root).unwrap_or_else(|err| {
        panic!("example `{slug}` (target kind `{kind}`) failed to load: {err}")
    });
    assert!(
        !graph.is_empty(),
        "example `{slug}` (target kind `{kind}`) declared no targets"
    );
    for target in &graph {
        assert!(
            target.diagnostics.is_empty(),
            "example `{slug}` target `{}` emitted diagnostics: {:?}",
            target.label.id,
            target.diagnostics
        );
    }
    let diagnostics = validate_workspace(root).unwrap_or_else(|err| {
        panic!("example `{slug}` (target kind `{kind}`) failed workspace validation: {err}")
    });
    assert!(
        diagnostics.is_empty(),
        "example `{slug}` (target kind `{kind}`) failed workspace validation: {diagnostics:?}"
    );
    if let Some(entrypoint) = entrypoint {
        let has = |target: &struo_frontend::GraphTarget, name: &str| {
            target.verbs.iter().any(|verb| verb.name == name)
        };
        // A target that can only run adds its targets for the event it is given.
        let only_runs = |target| has(target, "run") && !has(target, "build");
        assert!(
            graph.iter().any(|target| target.kind == entrypoint
                && target.deferred.is_none()
                && (only_runs(target) || has(target, "build") && (graph.iter().any(|promised| promised
                    .deferred
                    .as_ref()
                    .is_some_and(|expansion| expansion.owner == target.label))
                    || graph
                        .iter()
                        .any(|generated| generated.kind == kind && generated.deferred.is_none())))),
            "example `{slug}` has no `{entrypoint}` target that owns a deferred expansion or generates `{kind}`",
        );
    } else {
        assert!(
            graph
                .iter()
                .any(|target| target.kind == kind && target.deferred.is_none()),
            "example `{slug}` declares no target of target kind `{kind}`",
        );
    }
}

fn linux_apple_starter_loads_native_device_targets_without_diagnostics() {
    let schema = struo_frontend::built_in_target_kind_schema("apple_application").unwrap();
    let bundle = load_target_kind_example(&schema, "apple-application-linux").unwrap();
    let workspace = TempDir::new().unwrap();
    materialize(workspace.path(), &bundle);
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    assert_eq!(graph.len(), 2);
    assert!(graph.iter().all(|target| target.diagnostics.is_empty()));
    let diagnostics = validate_workspace(workspace.path()).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for target in graph {
        assert_eq!(
            target.attrs.get("platform"),
            Some(&struo_frontend::AttrValue::String("ios".into()))
        );
        assert_eq!(
            target.attrs.get("sdk_variant"),
            Some(&struo_frontend::AttrValue::String("device".into()))
        );
    }
}

fn every_schema_example_carries_meta() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    for schema in &schemas {
        for example in &schema.examples {
            let bundle =
                load_target_kind_example(schema, &example.slug).expect("example materializes");
            assert!(
                !example.name.is_empty(),
                "example `{}` (target kind `{}`) has an empty `name`",
                example.slug,
                schema.kind
            );
            assert!(
                !example.use_when.is_empty(),
                "example `{}` (target kind `{}`) has an empty `use_when`",
                example.slug,
                schema.kind
            );
            assert!(
                !bundle.files.is_empty(),
                "example `{}` (target kind `{}`) has no files",
                example.slug,
                schema.kind
            );
            assert!(
                bundle.files.iter().any(|f| f.path == "struo.star"),
                "example `{}` (target kind `{}`) ships no struo.star",
                example.slug,
                schema.kind
            );
            assert!(
                bundle
                    .files
                    .iter()
                    .all(|file| !file.path.split('/').any(|component| component == ".struo")),
                "example `{}` (target kind `{}`) exposes Struo runtime state",
                example.slug,
                schema.kind
            );
        }
    }
}

fn every_impl_backed_target_kind_has_a_schema_example() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    for schema in &schemas {
        if struo_frontend::analysis::target_kind_has_impl(&schema.kind)
            .expect("target kind impl lookup")
        {
            assert!(
                !schema.examples.is_empty(),
                "impl-backed target kind `{}` has no bundled starter example",
                schema.kind
            );
        }
    }
}

#[cfg(unix)]
// macOS temporary directories live under `/var`, a symbolic link to
// `/private/var`, so the workspace path differs from the one Go reports.
#[cfg(unix)]
fn go_native_project_loads_through_a_symlinked_workspace_path() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    let schema = schemas
        .iter()
        .find(|schema| schema.kind == "go_workspace")
        .expect("go_workspace schema");
    let bundle = load_target_kind_example(schema, "go-module-native-project")
        .expect("Go native project example materializes");
    let tmp = TempDir::new().expect("tempdir");
    let real = tmp.path().join("real");
    materialize(&real, &bundle);
    fs::remove_file(real.join("struo.star")).expect("remove explicit Struo manifest");
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("symlink workspace");

    let graph = struo_frontend::load_graph_workspace(&link)
        .expect("Go native project graph loads through a symlinked path");
    let kinds_by_id = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target.kind.as_str()))
        .collect::<BTreeMap<_, _>>();

    assert_eq!(
        kinds_by_id,
        BTreeMap::from([
            ("go", "go_workspace"),
            ("go-ready", "go_resolved_graph"),
            ("go-ready-packages", "go_package_probe"),
        ])
    );
    assert!(graph.iter().all(|target| target.diagnostics.is_empty()));
    let ready = graph
        .iter()
        .find(|target| target.label.id == "go-ready")
        .unwrap();
    let expansion = ready.deferred.as_ref().expect("lazy package discovery");
    assert_eq!(expansion.request.implementation, "go_discover_packages");
    assert_eq!(expansion.request.after, ["go-ready-packages"]);
    assert_eq!(
        expansion.request.read["go-ready-packages"],
        ["packages.json", "references.json"]
    );
    assert_eq!(expansion.request.selectors["go_"], "go-ready");
    let args = expansion.request.args.to_value();
    let inventory = args["inventory"].as_array().unwrap();
    for path in ["greeting/greeting.go", "greeting/greeting_test.go"] {
        assert!(inventory.contains(&serde_json::Value::from(path)));
    }
    assert_eq!(
        graph,
        struo_frontend::load_graph_workspace(&real).expect("canonical Go workspace graph")
    );
}

fn cargo_native_project_loads_without_a_struo_manifest() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    let schema = schemas
        .iter()
        .find(|schema| schema.kind == "cargo_workspace")
        .expect("cargo_workspace schema");
    let bundle = load_target_kind_example(schema, "cargo-workspace-native-project")
        .expect("Cargo native project example materializes");
    let tmp = TempDir::new().expect("tempdir");
    materialize(tmp.path(), &bundle);
    fs::remove_file(tmp.path().join("struo.star")).expect("remove explicit Struo manifest");

    let graph = struo_frontend::load_graph_workspace(tmp.path())
        .expect("Cargo native project graph loads without struo.star");
    let kinds_by_id = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target.kind.as_str()))
        .collect::<BTreeMap<_, _>>();

    assert_eq!(kinds_by_id.get("cargo"), Some(&"cargo_workspace"));
    assert_eq!(
        kinds_by_id.get("cargo_struo_native_project_example"),
        Some(&"rust_library")
    );
    assert_eq!(
        kinds_by_id.get("cargo_struo_native_project_example_unit_tests"),
        Some(&"rust_test")
    );
}

#[cfg(target_os = "macos")]
fn xcode_asset_symbols_setting_preserves_catalog_compilation() {
    let project = "Assets.xcodeproj/project.pbxproj";
    for enabled in [false, true] {
        let tmp = TempDir::new().unwrap();
        for (path, contents) in [
            (project, include_str!("../../../fixtures/xcode_asset_symbols/Assets.xcodeproj/project.pbxproj")),
            ("main.swift", include_str!("../../../fixtures/xcode_asset_symbols/main.swift")),
            ("Assets.xcassets/Contents.json", include_str!("../../../fixtures/xcode_asset_symbols/Assets.xcassets/Contents.json")),
            ("Assets.xcassets/brandPrimary.colorset/Contents.json", include_str!("../../../fixtures/xcode_asset_symbols/Assets.xcassets/brandPrimary.colorset/Contents.json")),
        ] {
            let destination = tmp.path().join(path);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::write(destination, contents).unwrap();
        }
        if enabled {
            let path = tmp.path().join(project);
            let source = fs::read_to_string(&path).unwrap();
            fs::write(
                path,
                source.replace(
                    "GENERATE_ASSET_SYMBOLS = NO",
                    "GENERATE_ASSET_SYMBOLS = YES",
                ),
            )
            .unwrap();
        }
        let graph = struo_frontend::load_graph_workspace(tmp.path()).unwrap();
        let app = graph
            .iter()
            .find(|target| target.kind == "apple_application")
            .unwrap();
        assert!(app.diagnostics.is_empty(), "{:?}", app.diagnostics);
        if !enabled {
            assert_eq!(
                app.attrs.get("asset_symbols"),
                Some(&AttrValue::Bool(false))
            );
        }
        let result = AnalysisEngine::for_workspace(tmp.path())
            .unwrap()
            .analyze_target(app, tmp.path(), &[])
            .unwrap();
        assert!(result.actions.iter().any(|action| action
            .outputs
            .iter()
            .any(|output| output.ends_with("/Assets.car"))));
        assert_eq!(
            result.actions.iter().any(|action| action
                .argv
                .iter()
                .any(|arg| arg == "--generate-swift-asset-symbols")),
            enabled
        );
        assert_eq!(
            result.actions.iter().any(|action| action
                .argv
                .iter()
                .any(|arg| arg.ends_with("/GeneratedAssetSymbols.swift"))
                && !action
                    .argv
                    .iter()
                    .any(|arg| arg == "--generate-swift-asset-symbols")),
            enabled
        );
    }
}

#[cfg(target_os = "macos")]
fn swift_package_configuration_resolves_only_the_workspace_alias() {
    run_with_isolated_swift_package_home(&["workspace-alias".as_ref()]);
}

#[cfg(target_os = "macos")]
fn check_swift_package_workspace_alias() {
    let tmp = TempDir::new_in("/var/tmp").expect("tempdir under the macOS /var alias");
    let root = tmp.path().join(".");
    fs::write(
        root.join("struo.star"),
        r#"swift_package_workspace(
    name = "project",
    package_path = "package",
    resolver_inputs = ["package/Package.swift"],
)
"#,
    )
    .unwrap();
    let package = root.join("package");
    let configuration = package.join(".swiftpm/configuration");
    fs::create_dir_all(&configuration).unwrap();
    fs::write(package.join("Package.swift"), "// swift-tools-version: 6.0\nimport PackageDescription\nlet package = Package(name: \"Fixture\")\n").unwrap();
    fs::write(
        configuration.join("registries.json"),
        r#"{"version":1,"registries":{"[default]":{"url":"https://fixture.invalid"}}}"#,
    )
    .unwrap();

    let accepted = struo_frontend::load_graph_workspace(&root).unwrap();
    let expansion = accepted
        .iter()
        .find_map(|target| target.deferred.as_ref())
        .unwrap_or_else(|| panic!("Swift configuration capture failed: {accepted:#?}"));
    assert_eq!(
        expansion.request.args.to_value()["registry_configuration"]["registries"]["[default]"]
            ["url"],
        "https://fixture.invalid"
    );

    for component in [package.clone(), package.join(".swiftpm")] {
        let real = component.with_extension("real");
        fs::rename(&component, &real).unwrap();
        std::os::unix::fs::symlink(real.file_name().unwrap(), &component).unwrap();
        let error = struo_frontend::load_graph_workspace(&root).unwrap_err();
        let expected = format!(
            "native configuration aliases are unsupported: {}",
            component
                .parent()
                .unwrap()
                .canonicalize()
                .unwrap()
                .join(component.file_name().unwrap())
                .display()
        );
        assert!(error.to_string().contains(&expected), "{error}");
        fs::remove_file(&component).unwrap();
        fs::rename(&real, &component).unwrap();
    }
}

// The native `swift_package` resolver namespaces its settled catalog and targets.
#[cfg(target_os = "macos")]
const SWIFT_PACKAGE_CATALOG: &str = "SwiftPackageGraph_414dee51f0d36e30";

#[cfg(target_os = "macos")]
fn swift_package_native_project_loads_without_a_struo_manifest() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    let schema = schemas
        .iter()
        .find(|schema| schema.kind == "swift_package_workspace")
        .expect("swift_package_workspace schema");
    let bundle = load_target_kind_example(schema, "swift-package-workspace-native-project")
        .expect("Swift Package Manager native project example materializes");
    let tmp = TempDir::new().expect("tempdir");
    materialize(tmp.path(), &bundle);
    fs::remove_file(tmp.path().join("struo.star")).expect("remove explicit Struo manifest");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            attrs: &["swift_flags"],
            ..Default::default()
        },
        |_| {},
    );
    assert!(
        !tmp.path().join(".build").exists(),
        "Struo must not create Swift Package Manager build state"
    );
    let kinds_by_id = graph
        .iter()
        .map(|target| (target.id.as_str(), target.kind.as_str()))
        .collect::<BTreeMap<_, _>>();

    assert_eq!(
        kinds_by_id.get("swift_package"),
        Some(&"swift_package_workspace")
    );
    assert_eq!(
        kinds_by_id.get(
            format!("{SWIFT_PACKAGE_CATALOG}_StruoNativeSwiftPackage_StruoNativeSwiftPackage")
                .as_str()
        ),
        Some(&"apple_library")
    );
    for target in graph.iter().filter(|target| target.kind == "apple_library") {
        let Some(AttrValue::List(flags)) = target.attrs.as_ref().unwrap().get("swift_flags") else {
            panic!("{} must declare Swift compilation flags", target.id);
        };
        assert!(flags.contains(&AttrValue::String("-j1".to_string())));
        assert!(flags.contains(&AttrValue::String("-enable-batch-mode".to_string())));
    }
}

#[cfg(target_os = "macos")]
fn swift_package_workspace_keeps_all_targets_of_a_library_product() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join("Sources/First")).expect("first source directory");
    fs::create_dir_all(tmp.path().join("Sources/Second")).expect("second source directory");
    fs::write(
        tmp.path().join("Package.swift"),
        r#"// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MultiProduct",
    products: [.library(name: "MultiProduct", targets: ["First", "Second"])],
    targets: [.target(name: "First"), .target(name: "Second")]
)
"#,
    )
    .expect("package manifest");
    fs::write(
        tmp.path().join("Sources/First/First.swift"),
        "public func first() {}\n",
    )
    .expect("first source");
    fs::write(
        tmp.path().join("Sources/Second/Second.swift"),
        "public func second() {}\n",
    )
    .expect("second source");

    let graph = build_deferred_example(tmp.path(), "swift_package", |_| {});
    let workspace = graph
        .iter()
        .find(|target| target.id == "swift_package")
        .expect("Swift package workspace target");
    assert_eq!(workspace.deps, [SWIFT_PACKAGE_CATALOG]);
    let catalog = graph
        .iter()
        .find(|target| target.id == SWIFT_PACKAGE_CATALOG && target.kind == "swift_package_catalog")
        .expect("Swift package workspace depends on its settled catalog");

    let products: Vec<_> = catalog
        .deps
        .iter()
        .map(|id| {
            graph
                .iter()
                .find(|target| &target.id == id)
                .expect("catalog dependency exists")
        })
        .filter(|target| target.kind != "swift_package_metadata")
        .collect();
    assert_eq!(
        products
            .iter()
            .map(|target| target.id.as_str())
            .collect::<Vec<_>>(),
        vec![
            format!("{SWIFT_PACKAGE_CATALOG}_MultiProduct_First"),
            format!("{SWIFT_PACKAGE_CATALOG}_MultiProduct_Second"),
        ]
    );
    for target in products {
        assert_eq!(
            target.kind, "apple_library",
            "catalog product {}",
            target.id
        );
    }
}

#[cfg(target_os = "macos")]
fn swift_package_workspace_includes_symbolic_link_sources() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join("Sources/App")).expect("app source directory");
    fs::create_dir_all(tmp.path().join("Shared")).expect("shared source directory");
    fs::write(
        tmp.path().join("Package.swift"),
        r#"// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "LinkedSource",
    products: [.library(name: "LinkedSource", targets: ["App"])],
    targets: [.target(name: "App")]
)
"#,
    )
    .expect("package manifest");
    fs::write(
        tmp.path().join("Shared/Serialization.swift"),
        "public struct Serialization {}\n",
    )
    .expect("shared source");
    symlink(
        "../../Shared/Serialization.swift",
        tmp.path().join("Sources/App/Serialization.swift"),
    )
    .expect("symbolic link source");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            srcs: true,
            ..Default::default()
        },
        |_| {},
    );
    let app = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_LinkedSource_App"))
        .expect("app target");
    assert!(app
        .srcs
        .as_ref()
        .unwrap()
        .iter()
        .any(|source| source == "Sources/App/Serialization.swift"));
}

#[cfg(target_os = "macos")]
fn swift_package_workspace_respects_declared_source_subdirectories() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join("Sources/Service/Included"))
        .expect("included source directory");
    fs::create_dir_all(tmp.path().join("Sources/Service/Excluded"))
        .expect("excluded source directory");
    fs::write(
        tmp.path().join("Package.swift"),
        r#"// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "DeclaredSources",
    products: [.library(name: "DeclaredSources", targets: ["Service"])],
    targets: [.target(name: "Service", sources: ["Included"])]
)
"#,
    )
    .expect("package manifest");
    fs::write(
        tmp.path().join("Sources/Service/Included/Included.swift"),
        "public struct Included {}\n",
    )
    .expect("included source");
    fs::write(
        tmp.path().join("Sources/Service/Excluded/Excluded.swift"),
        "public struct Excluded {}\n",
    )
    .expect("excluded source");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            srcs: true,
            ..Default::default()
        },
        |_| {},
    );
    let service = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_DeclaredSources_Service"))
        .expect("service target");

    let srcs = service.srcs.as_ref().unwrap();
    assert!(srcs
        .iter()
        .any(|source| source == "Sources/Service/Included/Included.swift"));
    assert!(!srcs
        .iter()
        .any(|source| source == "Sources/Service/Excluded/Excluded.swift"));
}

#[cfg(target_os = "macos")]
fn swift_package_workspace_enables_default_package_traits() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join("Sources/Feature")).expect("feature source directory");
    fs::write(
        tmp.path().join("Package.swift"),
        r#"// swift-tools-version: 6.1
import PackageDescription

let package = Package(
    name: "Traits",
    products: [.library(name: "Traits", targets: ["Feature"])],
    traits: ["Feature", .default(enabledTraits: ["Feature"])],
    targets: [.target(name: "Feature")]
)
"#,
    )
    .expect("package manifest");
    fs::write(
        tmp.path().join("Sources/Feature/Feature.swift"),
        "#if Feature\npublic struct Feature {}\n#endif\n",
    )
    .expect("feature source");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            attrs: &["defines"],
            ..Default::default()
        },
        |_| {},
    );
    let feature = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_Traits_Feature"))
        .expect("feature target");

    assert_eq!(
        feature.attrs.as_ref().unwrap().get("defines"),
        Some(&AttrValue::List(vec![
            AttrValue::String("SWIFT_PACKAGE".to_string()),
            AttrValue::String("DEBUG".to_string()),
            AttrValue::String("Feature".to_string()),
        ]))
    );
}

#[cfg(target_os = "macos")]
fn swift_package_workspace_lowers_executable_products_to_applications() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("CommandLine");
    fs::create_dir_all(root.join("Sources/Tool")).expect("tool source directory");
    fs::write(
        root.join("Package.swift"),
        r#"// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "CommandLine",
    products: [.executable(name: "Tool", targets: ["Tool"])],
    targets: [.executableTarget(name: "Tool")]
)
"#,
    )
    .expect("package manifest");
    fs::write(root.join("Sources/Tool/main.swift"), "print(\"hello\")\n").expect("tool source");

    let graph = build_deferred_example_projected(
        &root,
        "swift_package",
        ExampleProjection {
            attrs: &["bundle_id"],
            ..Default::default()
        },
        |_| {},
    );
    let tool = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_CommandLine_Tool"))
        .expect("tool target");

    assert_eq!(tool.kind, "apple_application");
    assert_eq!(
        tool.attrs.as_ref().unwrap().get("bundle_id"),
        Some(&AttrValue::String(
            "dev.struo.swift-package.commandline.tool".to_string()
        ))
    );
}

#[cfg(target_os = "macos")]
fn swift_package_workspace_links_the_cxx_runtime_for_cxx_targets() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join("Sources/Cxx")).expect("C++ source directory");
    fs::write(
        tmp.path().join("Package.swift"),
        r#"// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "CxxRuntime",
    products: [.library(name: "CxxRuntime", targets: ["Cxx"])],
    targets: [.target(name: "Cxx")]
)
"#,
    )
    .expect("package manifest");
    fs::write(
        tmp.path().join("Sources/Cxx/library.cpp"),
        "int answer() { return 42; }\n",
    )
    .expect("C++ source");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            attrs: &["linkopts"],
            ..Default::default()
        },
        |_| {},
    );
    let cxx = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_CxxRuntime_Cxx"))
        .expect("C++ target");

    assert_eq!(
        cxx.attrs.as_ref().unwrap().get("linkopts"),
        Some(&AttrValue::List(vec![AttrValue::String(
            "-lc++".to_string()
        )]))
    );
}

#[cfg(target_os = "macos")]
fn swift_package_workspace_preserves_root_c_target_modulemaps() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join("Sources/CModule/include"))
        .expect("C module include directory");
    fs::create_dir_all(tmp.path().join("Sources/App")).expect("app source directory");
    fs::write(
        tmp.path().join("Package.swift"),
        r#"// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "CModuleImport",
    products: [.library(name: "CModuleImport", targets: ["App"])],
    targets: [
        .target(name: "CModule"),
        .target(name: "App", dependencies: ["CModule"]),
    ]
)
"#,
    )
    .expect("package manifest");
    fs::write(
        tmp.path().join("Sources/CModule/module.c"),
        "int answer(void) { return 42; }\n",
    )
    .expect("C source");
    fs::write(
        tmp.path().join("Sources/CModule/include/module.h"),
        "int answer(void);\n",
    )
    .expect("C header");
    fs::write(
        tmp.path().join("Sources/CModule/include/module.modulemap"),
        "module CModule { header \"module.h\" export * }\n",
    )
    .expect("C module map");
    fs::write(
        tmp.path().join("Sources/App/App.swift"),
        "import CModule\npublic let value = answer()\n",
    )
    .expect("app source");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            attrs: &["modulemap"],
            ..Default::default()
        },
        |_| {},
    );
    let c_module = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_CModuleImport_CModule"))
        .expect("C module target");

    assert_eq!(
        c_module.attrs.as_ref().unwrap().get("modulemap"),
        Some(&AttrValue::String(
            "Sources/CModule/include/module.modulemap".to_string()
        ))
    );
}

#[cfg(target_os = "macos")]
fn fixture_git(directory: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .current_dir(directory);
    command
}

#[cfg(target_os = "macos")]
fn run_git(directory: &Path, args: &[&str]) {
    let status = fixture_git(directory).args(args).status().expect("run git");
    assert!(status.success(), "git command failed");
}

#[cfg(target_os = "macos")]
fn local_swift_package(root: &Path) -> (String, String) {
    let remote = root.join("remote-support");
    fs::create_dir_all(remote.join("Sources/RemoteSupport")).expect("remote source directory");
    fs::write(
        remote.join("Package.swift"),
        r#"// swift-tools-version: 6.1
import PackageDescription

let package = Package(
    name: "RemoteSupport",
    products: [.library(name: "RemoteSupport", targets: ["RemoteSupport"])],
    traits: [.trait(name: "RemoteFeature")],
    targets: [.target(name: "RemoteSupport")]
)
"#,
    )
    .expect("remote package manifest");
    fs::write(
        remote.join("Sources/RemoteSupport/RemoteSupport.swift"),
        "#if RemoteFeature\npublic func remoteValue() -> Int { 42 }\n#endif\n",
    )
    .expect("remote source");
    for args in [
        &["init", "--quiet"][..],
        &["config", "user.email", "struo@example.invalid"][..],
        &["config", "user.name", "Struo tests"][..],
        &["add", "."][..],
        &["commit", "--quiet", "-m", "initial"][..],
    ] {
        run_git(&remote, args);
    }
    run_git(&remote, &["tag", "1.0.0"]);
    (
        format!("file://{}", remote.display()),
        git_revision(&remote, "1.0.0"),
    )
}

#[cfg(target_os = "macos")]
fn git_revision(root: &Path, tag: &str) -> String {
    let output = fixture_git(root)
        .args(["rev-parse", tag])
        .output()
        .expect("read tagged revision");
    assert!(output.status.success(), "resolve tag {tag}");
    String::from_utf8(output.stdout)
        .expect("revision is UTF-8")
        .trim()
        .to_string()
}

#[cfg(target_os = "macos")]
fn swift_package_lock_proposal(root: &Path) -> serde_json::Value {
    let output = root.join(format!(
        ".struo/out/{SWIFT_PACKAGE_CATALOG}_Selection/Package.resolved"
    ));
    serde_json::from_slice(&fs::read(output).expect("materialized native lock proposal"))
        .expect("native lock proposal is JSON")
}

#[cfg(target_os = "macos")]
fn swift_package_remote_source(graph: &[ExampleTarget]) -> (&ExampleTarget, &Path) {
    let library = graph
        .iter()
        .find(|target| {
            target.kind == "apple_library"
                && target.attrs.as_ref().unwrap().get("module_name")
                    == Some(&AttrValue::String("RemoteSupport".to_string()))
        })
        .expect("directly lowered remote library");
    let source = library
        .srcs
        .as_ref()
        .unwrap()
        .iter()
        .map(Path::new)
        .find(|path| {
            path.starts_with(".struo/out")
                && path.ends_with("source/Sources/RemoteSupport/RemoteSupport.swift")
        })
        .expect("remote library compiles from a materialized acquisition");
    (library, source)
}

#[cfg(target_os = "macos")]
fn swift_package_native_project_lowers_remote_packages_directly() {
    let tmp = TempDir::new().expect("tempdir");
    let (remote_url, revision) = local_swift_package(tmp.path());

    fs::create_dir_all(tmp.path().join("Sources/App")).expect("source directory");
    fs::create_dir_all(tmp.path().join("Tests/AppTests")).expect("test source directory");
    fs::write(
        tmp.path().join("Package.swift"),
        format!(
            r#"// swift-tools-version: 6.1
import PackageDescription

let package = Package(
    name: "LazyRemote",
    products: [.library(name: "App", targets: ["App"])],
    dependencies: [
        .package(url: "{remote_url}", exact: "1.0.0", traits: ["RemoteFeature"]),
    ],
    targets: [
        .target(name: "App", dependencies: [
            .product(name: "RemoteSupport", package: "remote-support"),
        ]),
        .testTarget(name: "AppTests", dependencies: ["App"]),
    ]
)
"#
        ),
    )
    .expect("package manifest");
    fs::write(
        tmp.path().join("Package.resolved"),
        serde_json::to_vec(&serde_json::json!({
            "version": 3,
            "pins": [{
                "identity": "remote-support",
                "kind": "remoteSourceControl",
                "location": remote_url,
                "state": {"revision": revision, "version": "1.0.0"},
            }],
        }))
        .expect("package lock encoding"),
    )
    .expect("package lock");
    fs::write(
        tmp.path().join("Sources/App/App.swift"),
        "import RemoteSupport\n",
    )
    .expect("source file");
    fs::write(
        tmp.path().join("Tests/AppTests/AppTests.swift"),
        "import XCTest\n@testable import App\n",
    )
    .expect("test source file");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            srcs: true,
            attrs: &["module_name", "defines", "product_name"],
        },
        |root| {
            let lockfile = swift_package_lock_proposal(root);
            assert_eq!(lockfile["pins"][0]["identity"], "remote-support");
            assert_eq!(lockfile["pins"][0]["state"]["version"], "1.0.0");
            assert_eq!(lockfile["pins"][0]["state"]["revision"], revision);
        },
    );
    assert!(
        !tmp.path().join(".build").exists(),
        "Struo must not create Swift Package Manager build state"
    );
    assert!(
        !graph
            .iter()
            .any(|target| target.kind == "swift_package_dependencies"),
        "native package lowering must not delegate compilation to Swift Package Manager"
    );
    let (remote, source) = swift_package_remote_source(&graph);
    assert!(
        tmp.path()
            .join(source.ancestors().nth(3).unwrap())
            .join("Package.swift")
            .is_file(),
        "the pinned remote source must be materialized for direct compilation"
    );
    assert!(matches!(
        remote.attrs.as_ref().unwrap().get("defines"),
        Some(AttrValue::List(defines))
            if defines.contains(&AttrValue::String("RemoteFeature".to_string()))
    ));
    let app = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_LazyRemote_App"))
        .expect("first-party app target");
    assert!(app.deps.contains(&remote.id));
    let tests = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_LazyRemote_AppTests"))
        .expect("directly lowered test bundle");
    assert_eq!(tests.kind, "apple_test_bundle");
    let attrs = tests.attrs.as_ref().unwrap();
    assert_eq!(
        attrs.get("product_name"),
        Some(&AttrValue::String("AppTests".to_string()))
    );
    assert!(!attrs.contains_key("module_name"));
    assert!(tests.deps.contains(&app.id));
}

#[cfg(target_os = "macos")]
fn swift_package_native_project_resolves_a_pin_the_manifest_no_longer_allows() {
    let tmp = TempDir::new().expect("tempdir");
    let (remote_url, first) = local_swift_package(tmp.path());
    let remote = tmp.path().join("remote-support");
    fs::write(
        remote.join("Sources/RemoteSupport/RemoteSupport.swift"),
        "public func remoteValue() -> Int { 2 }\n",
    )
    .expect("second remote source");
    run_git(&remote, &["commit", "--quiet", "-am", "second"]);
    run_git(&remote, &["tag", "2.0.0"]);
    let second = git_revision(&remote, "2.0.0");

    fs::create_dir_all(tmp.path().join("Sources/App")).expect("source directory");
    fs::write(
        tmp.path().join("Sources/App/App.swift"),
        "import RemoteSupport\n",
    )
    .expect("source file");
    fs::write(
        tmp.path().join("Package.swift"),
        format!(
            r#"// swift-tools-version: 6.1
import PackageDescription

let package = Package(
    name: "BumpedRemote",
    products: [.library(name: "App", targets: ["App"])],
    dependencies: [.package(url: "{remote_url}", from: "2.0.0")],
    targets: [.target(name: "App", dependencies: [.product(name: "RemoteSupport", package: "remote-support")])]
)
"#
        ),
    )
    .expect("package manifest");
    let source_lock = serde_json::to_vec(&serde_json::json!({
        "version": 3,
        "pins": [{
            "identity": "remote-support",
            "kind": "remoteSourceControl",
            "location": remote_url,
            "state": {"revision": first, "version": "1.0.0"},
        }],
    }))
    .expect("package lock encoding");
    fs::write(tmp.path().join("Package.resolved"), &source_lock).expect("package lock");

    let graph = build_deferred_example_projected(
        tmp.path(),
        "swift_package",
        ExampleProjection {
            srcs: true,
            attrs: &["module_name"],
        },
        |root| {
            let lockfile = swift_package_lock_proposal(root);
            assert_eq!(lockfile["pins"][0]["identity"], "remote-support");
            assert_eq!(lockfile["pins"][0]["state"]["version"], "2.0.0");
            assert_eq!(lockfile["pins"][0]["state"]["revision"], second);
            assert_eq!(
                fs::read(root.join("Package.resolved")).expect("source lockfile"),
                source_lock
            );
        },
    );
    let (remote, source) = swift_package_remote_source(&graph);
    let app = graph
        .iter()
        .find(|target| target.id == format!("{SWIFT_PACKAGE_CATALOG}_BumpedRemote_App"))
        .expect("first-party app target");
    let catalog = graph
        .iter()
        .find(|target| target.id == SWIFT_PACKAGE_CATALOG && target.kind == "swift_package_catalog")
        .expect("settled Swift package catalog");
    assert!(graph
        .iter()
        .any(|target| target.id == "swift_package" && target.deps.contains(&catalog.id)));
    assert!(catalog.deps.contains(&app.id));
    assert!(app.deps.contains(&remote.id));
    assert_eq!(
        fs::read_to_string(tmp.path().join(source)).expect("checked out remote source"),
        "public func remoteValue() -> Int { 2 }\n",
        "the build must compile the version the manifest requires, not the outdated pin"
    );
}

#[cfg(unix)]
fn mix_native_project_lints_in_the_development_environment() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    let schema = schemas
        .iter()
        .find(|schema| schema.kind == "mix_workspace")
        .expect("mix_workspace schema");
    let bundle = load_target_kind_example(schema, "mix-workspace-native-project")
        .expect("Mix native project example materializes");
    let tmp = TempDir::new().expect("tempdir");
    materialize(tmp.path(), &bundle);

    let graph = struo_frontend::load_graph_workspace(tmp.path()).expect("Mix example graph loads");
    let lint = graph
        .iter()
        .find(|target| target.label.id == "mix_lint")
        .expect("mix_lint target");

    assert_eq!(
        lint.attrs.get("mix_env"),
        Some(&AttrValue::String("dev".to_string()))
    );
}

fn native_mobile_shared_code_example_wires_cross_platform_apps() {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    for kind in [
        "swift_android_library",
        "kotlin_apple_framework",
        "rust_mobile_library",
        "android_binary",
        "apple_application",
    ] {
        let schema = schemas
            .iter()
            .find(|schema| schema.kind == kind)
            .unwrap_or_else(|| panic!("missing `{kind}` schema"));
        assert!(
            schema
                .examples
                .iter()
                .any(|example| example.slug == "native-mobile-shared-code-e2e"),
            "`{kind}` should expose the composed shared-code example"
        );
    }

    let swift_schema = schemas
        .iter()
        .find(|schema| schema.kind == "swift_android_library")
        .expect("swift_android_library schema");
    let bundle = load_target_kind_example(swift_schema, "native-mobile-shared-code-e2e")
        .expect("native mobile example materializes");
    let tmp = TempDir::new().expect("tempdir");
    materialize(tmp.path(), &bundle);
    let graph = struo_frontend::load_graph_workspace(tmp.path()).expect("example graph loads");
    let by_id = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();

    let android_app = by_id.get("AndroidApp").expect("AndroidApp target");
    assert_eq!(android_app.kind, "android_binary");
    assert_eq!(
        android_app.deps,
        vec!["SharedSwiftAndroid".to_string(), "SharedRust".to_string()]
    );

    let apple_app = by_id.get("AppleApp").expect("AppleApp target");
    assert_eq!(apple_app.kind, "apple_application");
    assert_eq!(
        apple_app.deps,
        vec!["SharedKotlinApple".to_string(), "SharedRust".to_string()]
    );

    assert_eq!(
        by_id
            .keys()
            .filter(|id| id.starts_with("SharedRust"))
            .count(),
        1
    );
    assert!(by_id
        .get("SharedSwiftAndroid")
        .expect("SharedSwiftAndroid target")
        .providers
        .contains(&"android_native_library".to_string()));
    assert!(by_id
        .get("SharedKotlinApple")
        .expect("SharedKotlinApple target")
        .providers
        .contains(&"apple_framework".to_string()));
    let shared_rust = by_id.get("SharedRust").expect("SharedRust target");
    assert_eq!(shared_rust.kind, "rust_mobile_library");
    assert!(shared_rust
        .providers
        .contains(&"android_native_library".to_string()));
    assert!(shared_rust
        .providers
        .contains(&"apple_linkable".to_string()));
}

#[cfg(unix)]
fn native_mobile_shared_code_example_declares_android_native_packaging_actions() {
    let tmp = TempDir::new().expect("tempdir");
    let android_app = native_mobile_android_app(tmp.path());
    let result = analyze_native_mobile_android_app(tmp.path(), &android_app);
    let staged_sources = staged_android_native_sources(&result);

    assert!(
        staged_sources
            .iter()
            .any(|source| source.ends_with("libSharedSwift.so")),
        "{staged_sources:?}"
    );
    assert!(
        staged_sources
            .iter()
            .any(|source| source.ends_with("libshared_rust.so")),
        "{staged_sources:?}"
    );
    assert!(
        staged_sources
            .iter()
            .any(|source| source.ends_with("libc++_shared.so")),
        "{staged_sources:?}"
    );
    assert!(result
        .actions
        .iter()
        .any(|action| action.identifier.as_deref() == Some("SharedRust:rustc:android")));
    assert!(!result
        .actions
        .iter()
        .any(|action| action.identifier.as_deref() == Some("SharedRust:rustc:apple")));
    assert!(declares_android_native_apk_action(&result));
}

#[cfg(unix)]
fn native_mobile_android_app(root: &Path) -> GraphTarget {
    let graph = materialized_native_mobile_graph(root);
    let mut android_app = graph
        .into_iter()
        .find(|target| target.label.id == "AndroidApp")
        .expect("AndroidApp target");
    configure_fake_android_tools(root, &mut android_app);
    android_app
}

#[cfg(unix)]
fn materialized_native_mobile_graph(root: &Path) -> Vec<GraphTarget> {
    let schemas = built_in_target_kind_schemas_result().expect("built-in target kind schemas load");
    let swift_schema = schemas
        .iter()
        .find(|schema| schema.kind == "swift_android_library")
        .expect("swift_android_library schema");
    let bundle = load_target_kind_example(swift_schema, "native-mobile-shared-code-e2e")
        .expect("native mobile example materializes");

    materialize(root, &bundle);
    struo_frontend::load_graph_workspace(root).expect("example graph loads")
}

#[cfg(unix)]
fn configure_fake_android_tools(root: &Path, android_app: &mut GraphTarget) {
    let tools = root.join("tools");
    fs::create_dir_all(&tools).unwrap();
    for tool in [
        "aapt2",
        "apksigner",
        "d8",
        "java",
        "javac",
        "jar",
        "kotlinc",
        "zipalign",
    ] {
        write_executable(
            &tools.join(tool),
            "#!/bin/sh\ncase \"$1\" in version|--version|-version) echo \"$0 test\" ;; *) echo \"$0 test\" ;; esac\n",
        );
    }
    let sdk = root.join("android-sdk");
    let attr_paths = [
        ("android_sdk", sdk.to_string_lossy().into_owned()),
        ("compile_sdk", "35".to_string()),
        ("build_tools_version", "35.0.0".to_string()),
        ("signing", "none".to_string()),
        ("aapt2", tools.join("aapt2").to_string_lossy().into_owned()),
        (
            "apksigner",
            tools.join("apksigner").to_string_lossy().into_owned(),
        ),
        ("d8", tools.join("d8").to_string_lossy().into_owned()),
        ("java", tools.join("java").to_string_lossy().into_owned()),
        ("javac", tools.join("javac").to_string_lossy().into_owned()),
        ("jar", tools.join("jar").to_string_lossy().into_owned()),
        (
            "kotlinc",
            tools.join("kotlinc").to_string_lossy().into_owned(),
        ),
        (
            "kotlin_stdlib",
            tools
                .join("kotlin-stdlib.jar")
                .to_string_lossy()
                .into_owned(),
        ),
        (
            "zipalign",
            tools.join("zipalign").to_string_lossy().into_owned(),
        ),
    ];
    for (key, value) in attr_paths {
        android_app
            .attrs
            .insert(key.to_string(), AttrValue::String(value));
    }
}

#[cfg(unix)]
fn analyze_native_mobile_android_app(root: &Path, android_app: &GraphTarget) -> AnalysisResult {
    let engine = AnalysisEngine::for_workspace(root).expect("analysis engine");
    engine
        .analyze_target(
            android_app,
            root,
            &native_mobile_android_dep_providers(root),
        )
        .expect("AndroidApp analysis")
}

#[cfg(unix)]
fn native_mobile_android_dep_providers(root: &Path) -> [serde_json::Value; 2] {
    let fake_ndk = root.join("android-ndk");
    for tag in [
        "darwin-arm64",
        "darwin-x86_64",
        "linux-arm64",
        "linux-x86_64",
    ] {
        let bin_dir = fake_ndk
            .join("toolchains/llvm/prebuilt")
            .join(tag)
            .join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join("clang"), "").unwrap();
    }
    let fake_ndk = fake_ndk.to_string_lossy().into_owned();
    [
        json!({
            "label_id": "SharedSwiftAndroid",
            "target_kind": "swift_android_library",
            "android_native_libraries": [
                {"abi": "arm64-v8a", "path": ".struo/out/SharedSwiftAndroid/libSharedSwift.so"},
                {"abi": "arm64-v8a", "path": ".struo/out/SharedSwiftAndroid/libc++_shared.so"}
            ],
            "transitive_android_native_libraries": [
                {"abi": "arm64-v8a", "path": ".struo/out/SharedSwiftAndroid/libSharedSwift.so"},
                {"abi": "arm64-v8a", "path": ".struo/out/SharedSwiftAndroid/libc++_shared.so"}
            ],
        }),
        json!({
            "label": {"package": "", "name": "SharedRust", "id": "SharedRust"},
            "label_id": "SharedRust",
            "target_kind": "rust_mobile_library",
            "attrs": {
                "crate_name": "shared_rust",
                "crate_root": "shared/rust/src/lib.rs",
                "apple_target": "aarch64-apple-ios-sim",
                "android_target": "aarch64-linux-android",
                "android_abi": "arm64-v8a",
                "android_ndk": fake_ndk,
            },
            "srcs": ["shared/rust/src/**/*.rs"],
            "crate_name": "shared_rust",
            "root": "shared/rust/src/lib.rs",
            "apple_target": "aarch64-apple-ios-sim",
            "android_target": "aarch64-linux-android",
            "resolved_sources": ["shared/rust/src/lib.rs"],
            "source_inputs": ["shared/rust/src/lib.rs"],
            "build_script_inputs": [],
            "transitive_sources": ["shared/rust/src/lib.rs"],
        }),
    ]
}

#[cfg(unix)]
fn staged_android_native_sources(result: &AnalysisResult) -> Vec<String> {
    result
        .actions
        .iter()
        .filter_map(|action| match &action.operation {
            Some(struo_frontend::analysis::DeclaredActionOperation::CopyPath {
                sources,
                destination,
                ..
            }) if destination.contains("native_staging/lib/arm64-v8a") => sources.first(),
            _ => None,
        })
        .cloned()
        .collect()
}

#[cfg(unix)]
fn declares_android_native_apk_action(result: &AnalysisResult) -> bool {
    result.actions.iter().any(|action| {
        action
            .identifier
            .as_deref()
            .is_some_and(|id| id == "android_unsigned_apk_native:AndroidApp")
    })
}

fn materialize(root: &Path, example: &struo_frontend::TargetKindExampleBundle) {
    for file in &example.files {
        let path = root.join(&file.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap_or_else(|err| {
                panic!(
                    "creating {} for example `{}`: {err}",
                    parent.display(),
                    example.slug
                )
            });
        }
        fs::write(&path, file.decoded_contents().unwrap()).unwrap_or_else(|err| {
            panic!(
                "writing {} for example `{}`: {err}",
                path.display(),
                example.slug
            )
        });
    }
}

#[cfg(unix)]
fn write_executable(path: &Path, contents: &str) {
    use std::os::unix::fs::PermissionsExt;

    fs::write(path, contents).unwrap();
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).unwrap();
}
