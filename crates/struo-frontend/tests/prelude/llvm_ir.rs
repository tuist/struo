use super::*;

fn llvm_eval_prelude(body: &str) -> String {
    format!(
        r#"{prelude}
def host_os():
    return "linux"

def host_arch():
    return "x86_64"

def host_which(name):
    return "/tools/" + name

def host_command(argv, env = None, merge_stderr = None, check = None):
    return "clang version 23.1.8\n"

{body}
"#,
        prelude = all_prelude_source(),
    )
}

#[test]
fn llvm_binary_and_language_kinds_expose_llvm_ir_contract() {
    let binary_schema = built_in_target_kind_schema("llvm_binary")
        .expect("llvm_binary target kind should be registered");
    assert!(target_kind_has_impl("llvm_binary").unwrap());
    assert!(binary_schema.providers.iter().any(|p| p == "llvm_binary"));
    assert!(binary_schema
        .providers
        .iter()
        .any(|p| p == "struo_executable"));
    assert!(binary_schema
        .attrs
        .iter()
        .any(|a| a.name == "lto" && a.default.as_deref() == Some("thin")));
    assert!(binary_schema
        .attrs
        .iter()
        .any(|a| a.name == "ir_partitions"));
    assert!(binary_schema
        .examples
        .iter()
        .any(|e| e.slug == "llvm-binary-minimal"));

    for kind in ["c_library", "zig_static_library", "rust_library"] {
        let schema = built_in_target_kind_schema(kind).expect("kind schema");
        assert!(
            schema.providers.iter().any(|p| p == "llvm_ir_provider"),
            "{kind} should emit llvm_ir_provider"
        );
        assert!(
            schema.attrs.iter().any(|a| a.name == "llvm_ir_mode"),
            "{kind} should accept llvm_ir_mode"
        );
        assert!(
            schema.attrs.iter().any(|a| a.name == "llvm_ir_partitions"),
            "{kind} should accept llvm_ir_partitions"
        );
    }
}

#[test]
fn c_library_thin_lto_partitioned_emits_independent_prelink_shards() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("pkg/src")).unwrap();
    std::fs::create_dir_all(root.join("pkg/include")).unwrap();
    std::fs::write(root.join("pkg/include/math.h"), "int f(int);\n").unwrap();
    std::fs::write(
        root.join("pkg/src/math.c"),
        "int f(int x) { return x + 1; }\n",
    )
    .unwrap();

    let source = llvm_eval_prelude(
        r#"
ctx = {
    "label": {"package": "pkg", "name": "math", "id": "pkg/math"},
    "attr": {
        "hdrs": ["include/math.h"],
        "includes": ["include"],
        "llvm_ir_mode": "thin_lto",
        "llvm_ir_partitions": 3,
        "llvm_opt_level": "3",
    },
    "deps": [],
    "srcs": ["src/math.c"],
    "build_dir": ".struo/out/pkg/math",
    "scratch_dir": ".struo/tmp/analysis/pkg/math",
    "verb": "build",
}
result = repr(_c_library_impl(ctx))
"#,
    );

    let (store, result) = with_active_store(
        AnalysisStore::new(
            root.to_path_buf(),
            "pkg".to_string(),
            ".struo/out/pkg/math".to_string(),
        ),
        || eval_prelude_source_to_repr(source),
    );
    let provider = result.expect("c_library thin_lto should succeed");
    assert!(provider.contains("\"llvm_ir_provider\": True"));
    assert!(provider.contains("\"llvm_ir_replaces_archive\": \".struo/out/pkg/math/libmath.a\""));

    let emit = action_by_identifier(&store, "pkg/math:c-emit-ir:pkg_src_math.c");
    let emit_argv = emit.argv.to_vec();
    assert!(emit_argv.iter().any(|a| a == "-disable-llvm-passes"));
    assert!(emit_argv.iter().any(|a| a == "-emit-llvm"));
    assert!(emit_argv.iter().any(|a| a == "-O3"));

    let part = action_by_identifier(&store, "pkg/math:llvm-ir-partition:pkg_src_math.c");
    assert_eq!(part.outputs.len(), 4);

    for idx in 0..3 {
        let pre = action_by_identifier(
            &store,
            &format!("pkg/math:llvm-ir-prelink:pkg_src_math.c_p00{idx}"),
        );
        assert!(
            !pre.depends_on_prior_actions,
            "pre-link shards must run in parallel without prior-action chaining"
        );
        assert_eq!(pre.inputs.len(), 1);
        assert_eq!(pre.outputs.len(), 2);
        let pre_argv = pre.argv.to_vec();
        assert!(pre_argv.iter().any(|a| a == "-flto=thin"));
        assert!(pre_argv
            .iter()
            .any(|a| a.starts_with("-fthin-link-bitcode=")));
        assert!(pre_argv.iter().any(|a| a == "-O3"));
    }
}

#[test]
fn llvm_binary_thinlto_backend_plan_uses_exact_minimal_imports() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    let thin_dir = root.join(".struo/out/app/llvm_ir/thin");
    let shard0_dir = thin_dir.join(".struo/out/math/llvm_ir/prelink");
    std::fs::create_dir_all(&shard0_dir).unwrap();
    let rsp_rel = ".struo/out/app/llvm_ir/thin/thinlto.rsp";
    let bc0 = ".struo/out/math/llvm_ir/prelink/p000.o";
    let bc1 = ".struo/out/math/llvm_ir/prelink/p001.o";
    let bc2 = ".struo/out/math/llvm_ir/prelink/p002.o";
    std::fs::write(
        root.join(rsp_rel),
        format!(".struo/out/app/llvm_ir/thin/{bc0}\n.struo/out/app/llvm_ir/thin/{bc1}\n"),
    )
    .unwrap();
    std::fs::write(
        root.join(format!(".struo/out/app/llvm_ir/thin/{bc0}.imports")),
        format!("{bc1}\n"),
    )
    .unwrap();
    std::fs::write(
        root.join(format!(".struo/out/app/llvm_ir/thin/{bc1}.imports")),
        "",
    )
    .unwrap();
    std::fs::write(
        root.join(format!(".struo/out/app/llvm_ir/thin/{bc2}.imports")),
        "",
    )
    .unwrap();

    let source = llvm_eval_prelude(
        r#"
thin_root = ".struo/out/app/llvm_ir/thin"
spec = {
    "label": "app",
    "target_name": "app",
    "rsp": thin_root + "/thinlto.rsp",
    "thin_root": thin_root,
    "units": [
        {
            "id": uid,
            "bitcode": ".struo/out/math/llvm_ir/prelink/" + uid + ".o",
            "thinlto_bc": thin_root + "/.struo/out/math/llvm_ir/prelink/" + uid + ".o.thinlto.bc",
            "imports": thin_root + "/.struo/out/math/llvm_ir/prelink/" + uid + ".o.imports",
            "native_obj": thin_root + "/.struo/out/math/llvm_ir/prelink/" + uid + ".o.native.o",
            "flags": [],
        }
        for uid in ["p000", "p001", "p002"]
    ],
    "clang": "/tools/clang",
    "driver": "/tools/clang",
    "linker_flags": ["-fuse-ld=/tools/ld.lld", "-Wl,--gc-sections", "-Wl,--icf=safe"],
    "opt_flag": "-O3",
    "gc_sections": True,
    "non_lto_static_libs": [],
    "dynamic_libs": [],
    "linkopts": [],
    "output": ".struo/out/app/app",
    "env": {},
    "toolchain_identity": "llvm-23",
}
llvm_ir_thinlto_backend_plan({"args": spec})
result = "ok"
"#,
    );

    let (store, result) = with_active_store(
        AnalysisStore::new(
            root.to_path_buf(),
            String::new(),
            ".struo/out/app".to_string(),
        ),
        || eval_prelude_source_to_repr(source),
    );
    assert_eq!(result.unwrap(), "ok");

    let b0 = action_by_identifier(&store, "app:llvm-thinlto-backend:p000");
    assert_eq!(
        b0.inputs,
        vec![
            bc0.to_string(),
            format!(".struo/out/app/llvm_ir/thin/{bc0}.thinlto.bc"),
            bc1.to_string(),
        ]
    );
    let b1 = action_by_identifier(&store, "app:llvm-thinlto-backend:p001");
    assert_eq!(
        b1.inputs,
        vec![
            bc1.to_string(),
            format!(".struo/out/app/llvm_ir/thin/{bc1}.thinlto.bc"),
        ]
    );
    assert!(
        store
            .actions
            .iter()
            .all(|a| a.identifier.as_deref() != Some("app:llvm-thinlto-backend:p002")),
        "inactive ThinLTO unit must be skipped"
    );
}

#[test]
fn llvm_binary_lto_off_retains_replaced_and_native_archives() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.c"), "int main(void) { return 0; }\n").unwrap();
    let off_source = llvm_eval_prelude(
        r#"
ctx = {
    "label": {"package": "", "name": "app", "id": "app"},
    "attr": {"lto": "off", "opt_level": "3"},
    "deps": [
        {
            "c_provider": True,
            "llvm_ir_provider": True,
            "llvm_ir_replaces_archive": ".struo/out/math/libmath.a",
            "transitive_llvm_ir_replaced_archives": [".struo/out/math/libmath.a"],
            "transitive_llvm_ir_units": [{"id": "u0", "bitcode": ".struo/out/math/u0.o", "indexing_bitcode": ".struo/out/math/u0.indexing.o", "flags": []}],
            "transitive_static_libraries": transitive_set(direct = [".struo/out/math/libmath.a"]),
        },
        {
            "native_linkable": True,
            "transitive_archives": [".struo/out/rust_lib/librust_lib.a"],
        },
    ],
    "srcs": ["src/main.c"],
    "build_dir": ".struo/out/app",
    "scratch_dir": ".struo/tmp/analysis/app",
    "verb": "build",
}
result = repr(_llvm_binary_impl(ctx))
"#,
    );
    let (off_store, off_res) = with_active_store(
        AnalysisStore::new(
            root.to_path_buf(),
            String::new(),
            ".struo/out/app".to_string(),
        ),
        || eval_prelude_source_to_repr(off_source),
    );
    off_res.expect("lto=off should succeed");
    let link = action_by_identifier(&off_store, "app:llvm-link");
    let link_argv = link.argv.to_vec();
    assert!(link_argv.iter().any(|a| a == ".struo/out/math/libmath.a"));
    assert!(link_argv
        .iter()
        .any(|a| a == ".struo/out/rust_lib/librust_lib.a"));
}

fn synthetic_partition_ir(extra_str_at_top: bool, edited_body: &str) -> String {
    let (s0, s1_name, s2_name) = if extra_str_at_top {
        (
            "@.str.0 = private unnamed_addr constant [6 x i8] c\"added\\00\", align 1\n",
            "@.str.1",
            "@.str.2",
        )
    } else {
        ("", "@.str.0", "@.str.1")
    };
    format!(
        r#"; ModuleID = 'synthetic'
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

$tpl_fn = comdat any

{s0}{s1_name} = private unnamed_addr constant [6 x i8] c"alpha\\00", align 1
{s2_name} = private unnamed_addr constant [5 x i8] c"beta\\00", align 1
@jt = internal constant [1 x ptr] [ptr blockaddress(@jump_fn, %bb1)], align 8
@llvm.global_ctors = appending global [1 x {{ i32, ptr, ptr }}] [{{ i32, ptr, ptr }} {{ i32 65535, ptr @ctor_fn, ptr null }}]

define internal i64 @shared_helper(i64 %x) #0 !guid !10 {{
entry:
  %r = add i64 %x, 1
  ret i64 %r
}}

define linkonce_odr i64 @tpl_fn(i64 %x) comdat #0 {{
entry:
  %r = mul i64 %x, 3
  ret i64 %r
}}

define i64 @fn_alpha(i64 %x) #0 {{
entry:
  %p = ptrtoint ptr {s1_name} to i64
  %a = call i64 @shared_helper(i64 %x)
  %b = call i64 @tpl_fn(i64 %a)
  {edited_body}
}}

define i64 @fn_beta(i64 %x) #0 {{
entry:
  %p = ptrtoint ptr {s2_name} to i64
  %a = call i64 @shared_helper(i64 %x)
  %b = call i64 @tpl_fn(i64 %a)
  %r = xor i64 %b, %p
  ret i64 %r
}}

define i64 @jump_fn(i64 %x) #0 {{
entry:
  %p = load ptr, ptr @jt, align 8
  indirectbr ptr %p, [label %bb1]
bb1:
  ret i64 %x
}}

define internal void @ctor_fn() #0 {{
entry:
  ret void
}}

attributes #0 = {{ nounwind }}

!10 = !{{i64 1234567890}}
"#
    )
}

#[test]
fn llvm_ir_partitioner_is_deterministic_content_stable_and_handles_edge_cases() {
    let python = ["python3", "python"].into_iter().find(|bin| {
        Command::new(bin)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    });
    let Some(python) = python else {
        return;
    };

    let script_source = llvm_eval_prelude("result = _llvm_ir_partitioner_script()");
    let workspace = TempDir::new().unwrap();
    let (_, raw_script) = with_active_store(
        AnalysisStore::new(
            workspace.path().to_path_buf(),
            String::new(),
            ".struo/out/test".to_string(),
        ),
        || eval_prelude_source_to_repr(script_source),
    );
    let script_path = workspace.path().join("partition_ir.py");
    std::fs::write(
        &script_path,
        raw_script.expect("extract partitioner script"),
    )
    .unwrap();

    let run_part = |ir: &str, out_dir: &Path| {
        let ir_path = out_dir.with_extension("ll");
        std::fs::write(&ir_path, ir).unwrap();
        std::fs::create_dir_all(out_dir).unwrap();
        let status = Command::new(python)
            .args([
                script_path.to_str().unwrap(),
                ir_path.to_str().unwrap(),
                out_dir.to_str().unwrap(),
                "4",
                "test:mod",
            ])
            .status()
            .unwrap();
        assert!(status.success(), "partitioner failed");
        (0..4)
            .map(|i| std::fs::read_to_string(out_dir.join(format!("part_{i:03}.ll"))).unwrap())
            .collect::<Vec<_>>()
    };

    let ir_v1 = synthetic_partition_ir(false, "%r = add i64 %b, %p\n  ret i64 %r");
    let shards_a = run_part(&ir_v1, &workspace.path().join("run_a"));
    let shards_b = run_part(&ir_v1, &workspace.path().join("run_b"));
    assert_eq!(shards_a, shards_b, "partitioner must be byte-deterministic");

    let joined = shards_a.join("\n");
    assert!(joined.contains("define dso_local hidden i64 @__struo_p_"));
    assert!(
        !joined.contains("!guid"),
        "promoted renamed definitions must strip stale !guid metadata"
    );
    assert!(joined.contains("define weak_odr i64 @tpl_fn("));

    let jump_table_shard = shards_a.iter().position(|s| s.contains("@jt =")).unwrap();
    let jump_fn_shard = shards_a
        .iter()
        .position(|s| s.contains("define i64 @jump_fn("))
        .unwrap();
    assert_eq!(jump_table_shard, jump_fn_shard);
    assert!(shards_a[0].contains("@llvm.global_ctors"));

    let ir_v2 = synthetic_partition_ir(true, "%r = sub i64 %b, %p\n  ret i64 %r");
    let shards_v2 = run_part(&ir_v2, &workspace.path().join("run_v2"));
    let alpha_shard = shards_a
        .iter()
        .position(|s| s.contains("define i64 @fn_alpha("))
        .unwrap();
    let beta_shard = shards_a
        .iter()
        .position(|s| s.contains("define i64 @fn_beta("))
        .unwrap();
    assert_ne!(shards_a[alpha_shard], shards_v2[alpha_shard]);
    if alpha_shard != beta_shard {
        assert_eq!(shards_a[beta_shard], shards_v2[beta_shard]);
    }
    let unchanged_count = (0..4).filter(|&i| shards_a[i] == shards_v2[i]).count();
    assert_eq!(unchanged_count, 3);
}

#[test]
fn zig_targets_accept_rust_libraries_only_in_an_llvm_ir_mode() {
    let workspace = TempDir::new().unwrap();
    for source in ["lib.rs", "user.rs", "main.zig"] {
        std::fs::write(workspace.path().join(source), "").unwrap();
    }
    for (mode, accepted) in [
        ("", false),
        ("llvm_ir_mode = \"\",", false),
        ("llvm_ir_mode = \"thin_lto\",", true),
        ("llvm_ir_mode = \"partitioned\",", true),
    ] {
        std::fs::write(
            workspace.path().join("struo.star"),
            format!(
                r#"rust_library(name = "core", srcs = ["lib.rs"], {mode})
zig_binary(name = "app", srcs = ["main.zig"], main = "main.zig", deps = ["core"])
rust_library(name = "user", srcs = ["user.rs"], deps = ["core"])
"#
            ),
        )
        .unwrap();

        let diagnostics = struo_frontend::validate_workspace(workspace.path()).unwrap();

        let rejected = diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.target.as_deref()))
            .collect::<Vec<_>>();
        let expected = if accepted {
            vec![]
        } else {
            vec![("incompatible_dependency_provider", Some("app"))]
        };
        assert_eq!(rejected, expected, "{mode}");
    }
}

#[test]
fn building_a_zig_target_with_a_plain_rust_library_names_the_library() {
    let workspace = TempDir::new().unwrap();
    for source in ["lib.rs", "main.zig"] {
        std::fs::write(workspace.path().join(source), "").unwrap();
    }
    let source = llvm_eval_prelude(
        r#"
core = _rust_library_impl({
    "label": {"package": "", "name": "core", "id": "core"},
    "attr": {"rustc": "/tools/rustc", "crate_root": "lib.rs"},
    "deps": [],
    "srcs": ["lib.rs"],
    "build_dir": ".struo/out/core",
    "scratch_dir": ".struo/tmp/analysis/core",
    "verb": "build",
})
result = repr(_zig_binary_impl({
    "label": {"package": "", "name": "app", "id": "app"},
    "attr": {"zig": "/tools/zig", "main": "main.zig"},
    "deps": [core],
    "srcs": ["main.zig"],
    "build_dir": ".struo/out/app",
    "scratch_dir": ".struo/tmp/analysis/app",
    "verb": "build",
}))
"#,
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        String::new(),
        ".struo/out/app".to_string(),
    );

    let (_, result) = with_active_store(store, || eval_prelude_source_to_repr(source));

    let error = result.unwrap_err();
    assert!(
        error.contains("incompatible_dependency_provider"),
        "{error}"
    );
    assert!(error.contains("`core`"), "{error}");
}
