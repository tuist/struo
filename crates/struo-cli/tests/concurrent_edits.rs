use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};

fn struo(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_struo"));
    command
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("LOCALAPPDATA", root)
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Different commands rewrite `struo.star`, so they have to wait for each
/// other as well as for themselves.
#[test]
fn edits_made_at_the_same_time_all_reach_the_manifest() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::write(root.join("struo.star"), "").unwrap();
    let mut expected = BTreeSet::new();
    let mut running = Vec::new();
    for index in 0..8 {
        let edit = root.join(format!("edit-{index}.json"));
        std::fs::write(
            &edit,
            format!(
                r#"{{"package":"","operations":[{{"op":"create","target":{{"name":"t{index}","kind":"filegroup"}}}}]}}"#
            ),
        )
        .unwrap();
        expected.insert(format!("name = \"t{index}\""));
        running.push(
            struo(root)
                .args(["edit", "apply", "--file"])
                .arg(edit)
                .spawn()
                .unwrap(),
        );
        expected.insert(format!("name = \"compiler-{index}\""));
        running.push(
            struo(root)
                .args(["edit", "toolchain", &format!("compiler-{index}")])
                .args(["--family", "example", "--select", "version=1"])
                .args(["--platform", "linux-x86_64"])
                .args(["--facts", &format!("facts-{index}.json")])
                .spawn()
                .unwrap(),
        );
    }

    for child in running {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let manifest = std::fs::read_to_string(root.join("struo.star")).unwrap();
    let missing = expected
        .iter()
        .filter(|name| !manifest.contains(name.as_str()))
        .collect::<Vec<_>>();
    assert!(missing.is_empty(), "missing {missing:?} in\n{manifest}");
}

/// Files saved while a build runs. A cache key names what the sources held
/// when it was computed, so a result built from anything else must not reach
/// the cache.
#[cfg(unix)]
mod saved_while_a_step_runs {
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Output};
    use std::time::{Duration, Instant};

    /// Reads the source only when the test says so, and ends only when the
    /// test says so.
    const STEP: &str = r#"echo run >> "$1/runs"; touch "$1/started"; until test -e "$1/read"; do sleep 0.02; done; cat src/u.txt; touch "$1/done"; until test -e "$1/end"; do sleep 0.02; done"#;

    const MODULE: &str = r#"
def _bundle(ctx):
    root = declare_output("bundle")
    run_action(argv = ["/bin/sh", "-c", 'mkdir -p "$1"; echo u0 > "$1/generated.txt"', "sh", root], outputs = [root], cacheable = False)
    return {"root": root}
def _generated(ctx, implicit, chain = False, rewrite = False):
    if ctx["deps"]:
        src = ctx["deps"][0]["root"] + "/generated.txt"
    else:
        src = declare_output("generated.txt")
        write_path(src, "u0\n")
    out = declare_output("middle.txt" if chain else "out.txt")
    rewritten = [ctx["deps"][0]["root"]] if rewrite else []
    run_action(argv = ["/bin/sh", "-c", ctx["attr"]["step"].replace("src/u.txt", src), "sh", ctx["attr"]["signals"]], inputs = [] if implicit else [src] + rewritten, rewritten_inputs = rewritten, depends_on_prior_actions = implicit, outputs = [out], stdout = out)
    if chain:
        final = declare_output("out.txt")
        run_action(argv = ["/bin/cat", out], depends_on_prior_actions = True, outputs = [final], stdout = final)
    return {}
def _file(ctx):
    out = declare_output("out.txt")
    run_action(argv = ["/bin/sh", "-c", ctx["attr"]["step"], "sh", ctx["attr"]["signals"]], inputs = ["src/u.txt"], outputs = [out], stdout = out)
    return {}
def _directory(ctx):
    out = declare_output("out.txt")
    run_action(argv = ["/bin/sh", "-c", ctx["attr"]["step"], "sh", ctx["attr"]["signals"]], inputs = ["src"], outputs = [out], stdout = out)
    return {}
def _holds_output(ctx):
    out = declare_output("out.txt")
    run_action(argv = ["/bin/sh", "-c", "mkdir -p src/made; echo made > src/made/file; " + ctx["attr"]["step"], "sh", ctx["attr"]["signals"]], inputs = ["src"], outputs = [out, "src/made/file"], stdout = out)
    return {}
def _made(ctx, cacheable):
    log = declare_output("log.txt")
    out = declare_output("out.txt")
    run_action(argv = ["/bin/sh", "-c", "(" + ctx["attr"]["step"] + ") > made.txt; echo > \"$2\"", "sh", ctx["attr"]["signals"], log], inputs = ["src/u.txt"], outputs = [log], cacheable = cacheable)
    run_action(argv = ["/bin/sh", "-c", "cat made.txt"], outputs = [out], stdout = out)
    return {}
def _creates(ctx):
    out = declare_output("out.txt")
    run_action(argv = ["/bin/sh", "-c", ctx["attr"]["step"], "sh", ctx["attr"]["signals"]], inputs = ["src/u.txt"], outputs = [out], create_dirs = ["src"], stdout = out)
    return {}
def _rewrites(ctx, inputs):
    read = declare_output("read.txt")
    log = declare_output("log.txt")
    out = declare_output("out.txt")
    run_action(argv = ["/bin/sh", "-c", "cat src/u.txt"], inputs = ["src/u.txt"], outputs = [read], stdout = read)
    run_action(argv = ["/bin/sh", "-c", "text=$(cat src/u.txt); echo \"$text\" > src/u.txt; echo > \"$1\"", "sh", log], inputs = inputs, outputs = [log], cacheable = False)
    run_action(argv = ["/bin/sh", "-c", "echo run >> \"$1/runs\"; cat src/u.txt", "sh", ctx["attr"]["signals"]], inputs = ["src/u.txt"], outputs = [out], stdout = out)
    return {}
def _in_place(ctx):
    out = declare_output("out.txt")
    run_action(argv = ["/bin/sh", "-c", "echo stamped >> src/stamped.txt; " + ctx["attr"]["step"], "sh", ctx["attr"]["signals"]], inputs = ["src/u.txt", "src/stamped.txt"], rewritten_inputs = ["src/stamped.txt"], outputs = [out], stdout = out)
    return {}
attrs = [attr("step", "string"), attr("signals", "string")]
bundle = target_kind(providers = ["bundle"], verbs = [verb("build", ["default"])], impl = _bundle)
child = target_kind(attrs = attrs, deps = [dep("deps", ["bundle"])], verbs = [verb("build", ["default"])], impl = lambda ctx: _generated(ctx, False, True))
child_rewrite = target_kind(attrs = attrs, deps = [dep("deps", ["bundle"])], verbs = [verb("build", ["default"])], impl = lambda ctx: _generated(ctx, False, True, True))
generated = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = lambda ctx: _generated(ctx, False))
chain = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = lambda ctx: _generated(ctx, False, True))
implicit = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = lambda ctx: _generated(ctx, True))
in_place = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = _in_place)
rewrites = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = lambda ctx: _rewrites(ctx, ["src/u.txt"]))
rewrites_undeclared = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = lambda ctx: _rewrites(ctx, []))
task = target_kind(attrs = [attr("srcs", "list<string>"), attr("argv_json", "string"), attr("outputs_json", "string")], verbs = [verb("build", ["default"])])
file = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = _file)
directory = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = _directory)
holds_output = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = _holds_output)
later = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = lambda ctx: _made(ctx, True))
later_uncached = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = lambda ctx: _made(ctx, False))
creates = target_kind(attrs = attrs, verbs = [verb("build", ["default"])], impl = _creates)
"#;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Edit {
        None,
        Kept,
        /// Undone after the step read it and before the step ended.
        Undone,
    }

    struct Fixture {
        root: tempfile::TempDir,
        kind: &'static str,
        tracker: bool,
    }

    impl Fixture {
        fn new(kind: &'static str, tracker: bool) -> Self {
            let root = tempfile::tempdir().unwrap();
            for directory in ["signals", "store"] {
                std::fs::create_dir(root.path().join(directory)).unwrap();
            }
            Self {
                root,
                kind,
                tracker,
            }
        }

        /// A checkout with a home of its own, so it shares only the cache.
        fn checkout(&self, name: &str) -> PathBuf {
            let root = self.root.path().join(name);
            for directory in ["src", "modules", "home"] {
                std::fs::create_dir_all(root.join(directory)).unwrap();
            }
            let store = self.root.path().join("store");
            let mut manifest = format!(
                "use_infrastructure(cache = {{'provider': 'shared'}})\ninfrastructure(name = 'shared', kind = 'object_store', url = 'file://{}')\n",
                store.display()
            );
            if self.is_script() {
                let script = format!(
                    "#!/bin/sh\n# struo input \"src/u.txt\"\nset -- '{}'\n",
                    self.signals().display()
                );
                if self.kind == "script" {
                    std::fs::write(root.join("step.sh"), format!("{script}{STEP}\n")).unwrap();
                } else if self.kind == "needs_rewrite" {
                    let needed = "text=$(cat src/u.txt); echo \"$text\" > src/u.txt";
                    std::fs::write(root.join("needed.sh"), format!("{script}{needed}\n")).unwrap();
                    let script =
                        script.replacen("set --", "# struo needs \"./needed.sh\"\nset --", 1);
                    let step = r#"echo run >> "$1/runs"; cat src/u.txt"#;
                    std::fs::write(root.join("step.sh"), format!("{script}{step}\n")).unwrap();
                } else {
                    let needed = format!("{script}({STEP}) > made.txt\n");
                    std::fs::write(root.join("needed.sh"), needed).unwrap();
                    let script = "#!/bin/sh\n# struo needs \"./needed.sh\"\ncat made.txt\n";
                    std::fs::write(root.join("step.sh"), script).unwrap();
                }
            } else if self.kind == "task" {
                let argv = serde_json::json!([
                    "/bin/sh",
                    "-c",
                    format!("({STEP}) > out.txt"),
                    "sh",
                    self.signals()
                ]);
                write!(
                    manifest,
                    "load('modules/k.star', 'task')\nmodules(paths = ['modules/*.star'])\ntask(name = 'step', srcs = ['src/u.txt'], argv_json = {:?}, outputs_json = '[\"out.txt\"]')\n",
                    argv.to_string()
                )
                .unwrap();
                std::fs::write(root.join("modules/k.star"), MODULE).unwrap();
            } else {
                let (producer, deps) = if self.kind.starts_with("child") {
                    ("bundle(name = 'producer')\n", "deps = ['./producer'], ")
                } else {
                    ("", "")
                };
                write!(
                    manifest,
                    "load('modules/k.star', '{0}', 'bundle')\nmodules(paths = ['modules/*.star'])\n{producer}{0}(name = 'step', {deps}step = {1:?}, signals = {2:?})\n",
                    self.kind,
                    STEP,
                    self.signals().display().to_string()
                )
                .unwrap();
                std::fs::write(root.join("modules/k.star"), MODULE).unwrap();
            }
            std::fs::write(root.join("struo.star"), manifest).unwrap();
            save(&root, "u0");
            root
        }

        fn is_script(&self) -> bool {
            matches!(self.kind, "script" | "needs" | "needs_rewrite")
        }

        fn signals(&self) -> PathBuf {
            self.root.path().join("signals")
        }

        fn start(&self, checkout: &Path) -> Child {
            let mut command = super::struo(&checkout.join("home"));
            command
                .current_dir(checkout)
                .env("XDG_RUNTIME_DIR", checkout.join("home"))
                .env("CI", "1")
                .env("STRUO_CHANGE_TRACKER", if self.tracker { "1" } else { "0" });
            if self.is_script() {
                command.args(["exec", "--", "/bin/sh", "step.sh"]);
            } else if self.kind == "task" {
                command.args(["run", "step"]);
            } else {
                command.args(["build", "step"]);
            }
            command.spawn().unwrap()
        }

        /// What a build of `checkout` produces.
        fn result(&self, checkout: &Path, output: &Output) -> String {
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            if self.is_script() {
                String::from_utf8_lossy(&output.stdout).trim().to_owned()
            } else {
                let output = if self.kind == "task" {
                    "out.txt"
                } else {
                    ".struo/out/step/out.txt"
                };
                std::fs::read_to_string(checkout.join(output))
                    .unwrap()
                    .trim()
                    .to_owned()
            }
        }

        fn build(&self, checkout: &Path) -> String {
            let output = self.start(checkout).wait_with_output().unwrap();
            self.result(checkout, &output)
        }

        /// Build `checkout` with `edit` made while the step runs.
        fn build_during(&self, checkout: &Path, edit: Edit) -> String {
            self.build_with_text(checkout, edit, "u1")
        }

        fn build_with_text(&self, checkout: &Path, edit: Edit, text: &str) -> String {
            let signal = |name: &str| std::fs::write(self.signals().join(name), "").unwrap();
            let build = self.start(checkout);
            wait_for(&self.signals().join("started"));
            let edit_input = |text| {
                let path = match self.kind {
                    "child" | "child_rewrite" => ".struo/out/producer/bundle/generated.txt",
                    "generated" | "implicit" | "chain" => ".struo/out/step/generated.txt",
                    _ => return save(checkout, text),
                };
                std::fs::write(checkout.join(path), format!("{text}\n")).unwrap();
            };
            if edit != Edit::None {
                edit_input(text);
            }
            signal("read");
            wait_for(&self.signals().join("done"));
            if edit == Edit::Undone {
                edit_input("u0");
            }
            signal("end");
            let output = build.wait_with_output().unwrap();
            self.result(checkout, &output)
        }

        fn runs(&self) -> usize {
            std::fs::read_to_string(self.signals().join("runs"))
                .unwrap()
                .lines()
                .count()
        }
    }

    fn save(checkout: &Path, text: &str) {
        std::fs::write(checkout.join("src/u.txt"), format!("{text}\n")).unwrap();
    }

    fn wait_for(path: &Path) {
        let started = Instant::now();
        while !path.exists() {
            assert!(
                started.elapsed() < Duration::from_mins(1),
                "no {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn check(kind: &'static str) {
        check_with(kind, &[false, true]);
    }

    fn check_with(kind: &'static str, trackers: &[bool]) {
        for &tracker in trackers {
            for edit in [Edit::Kept, Edit::Undone] {
                let case = format!("{kind} {edit:?} tracker={tracker}");
                let fixture = Fixture::new(kind, tracker);
                let first = fixture.checkout("first");
                assert_eq!(fixture.build_during(&first, edit), "u1", "{case}");
                let second = fixture.checkout("second");
                assert_eq!(fixture.build(&second), "u0", "another checkout: {case}");
                let current = if edit == Edit::Kept { "u1" } else { "u0" };
                assert_eq!(fixture.build(&first), current, "next build: {case}");
                let runs = fixture.runs();
                assert_eq!(fixture.build(&first), current, "unchanged: {case}");
                if kind != "later_uncached" {
                    assert_eq!(fixture.runs(), runs, "settles after one build: {case}");
                }
                save(&first, "u0");
                assert_eq!(fixture.build(&first), "u0", "after undoing: {case}");
                save(&first, "u1");
                assert_eq!(fixture.build(&first), "u1", "after saving again: {case}");
            }
        }
        if kind == "later_uncached" {
            return;
        }
        let fixture = Fixture::new(kind, false);
        let first = fixture.checkout("first");
        assert_eq!(fixture.build_during(&first, Edit::None), "u0");
        let second = fixture.checkout("second");
        assert_eq!(fixture.build(&second), "u0");
        assert_eq!(fixture.runs(), 1, "{kind}: an undisturbed result is shared");
    }

    #[test]
    fn different_undone_edits_do_not_share_an_implicit_consumer() {
        for kind in ["chain", "child", "child_rewrite"] {
            let fixture = Fixture::new(kind, false);
            for text in ["u1", "u2"] {
                let checkout = fixture.checkout(text);
                assert_eq!(fixture.build_with_text(&checkout, Edit::Undone, text), text);
                for name in ["started", "read", "done", "end"] {
                    std::fs::remove_file(fixture.signals().join(name)).unwrap();
                }
            }
        }
    }

    #[test]
    fn a_consumer_never_shares_a_result_from_a_changed_generated_input() {
        for kind in ["generated", "implicit"] {
            for edit in [Edit::None, Edit::Kept, Edit::Undone] {
                let fixture = Fixture::new(kind, false);
                let first = fixture.checkout("first");
                let built = if edit == Edit::None { "u0" } else { "u1" };
                assert_eq!(fixture.build_during(&first, edit), built, "{edit:?}");
                assert_eq!(fixture.build(&fixture.checkout("second")), "u0", "{edit:?}");
                assert_eq!(
                    fixture.runs(),
                    if edit == Edit::None { 1 } else { 2 },
                    "{kind} {edit:?}"
                );
            }
        }
    }

    #[test]
    fn a_rule_never_caches_the_result_under_the_earlier_file() {
        check("file");
    }

    #[test]
    fn a_rule_that_reads_a_directory_never_caches_it_either() {
        check("directory");
    }

    #[test]
    fn a_rule_that_writes_into_the_directory_it_reads_still_shares_its_result() {
        check("holds_output");
    }

    #[test]
    fn a_later_action_never_caches_what_an_earlier_one_made_of_it() {
        check_with("later", &[false]);
        check_with("later_uncached", &[false]);
    }

    /// Formatters and version scripts often write a source back unchanged.
    #[test]
    fn steps_after_one_that_rewrites_its_own_source_stay_cached() {
        for kind in ["rewrites", "rewrites_undeclared", "needs_rewrite"] {
            let fixture = Fixture::new(kind, false);
            let first = fixture.checkout("first");
            for build in 0..3 {
                assert_eq!(fixture.build(&first), "u0", "{kind} build {build}");
            }
            assert_eq!(fixture.build(&fixture.checkout("second")), "u0", "{kind}");
            assert_eq!(fixture.runs(), 1, "{kind}");
            save(&first, "u1");
            assert_eq!(fixture.build(&first), "u1", "{kind} after an edit");
        }
    }

    /// Such as a version script that updates a manifest in place.
    #[test]
    fn a_rule_can_name_the_source_it_changes_and_only_that_one() {
        for edit in [Edit::None, Edit::Kept, Edit::Undone] {
            let fixture = Fixture::new("in_place", false);
            let [first, second] = ["first", "second"].map(|name| {
                let checkout = fixture.checkout(name);
                std::fs::write(checkout.join("src/stamped.txt"), "").unwrap();
                checkout
            });
            let built = if edit == Edit::None { "u0" } else { "u1" };
            assert_eq!(fixture.build_during(&first, edit), built, "{edit:?}");
            assert_eq!(fixture.build(&second), "u0", "{edit:?}");
            let runs = if edit == Edit::None { 1 } else { 2 };
            assert_eq!(fixture.runs(), runs, "{edit:?}");
        }
    }

    #[test]
    fn a_task_never_caches_the_result_under_the_earlier_file() {
        check_with("task", &[false]);
    }

    #[test]
    fn a_rule_that_creates_the_directory_it_reads_from_never_caches_it_either() {
        check_with("creates", &[false]);
    }

    #[test]
    fn a_script_never_caches_what_a_script_it_needs_made_of_it() {
        check_with("needs", &[false]);
    }

    #[test]
    fn a_script_never_caches_the_result_under_the_earlier_file() {
        check("script");
    }
}
