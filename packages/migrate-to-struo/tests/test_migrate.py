import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from migrate_to_struo.__main__ import main  # noqa: E402
from migrate_to_struo.workspace import migrate  # noqa: E402

RUST = 'load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_library", "rust_test")\n'


def workspace(files):
    root = Path(tempfile.mkdtemp())
    files = {"MODULE.bazel": 'module(name = "t")\n', **files}
    for path, text in files.items():
        (root / path).parent.mkdir(parents=True, exist_ok=True)
        (root / path).write_text(text)
    return root


def star(root, package):
    migration = migrate(root)
    return migration, migration.render(next(p for p in migration.packages if p.path == package))


def messages(migration, severity):
    return [f.message for f in migration.findings if f.severity == severity]


class MigrateTest(unittest.TestCase):
    def test_targets_without_visibility_stay_private_as_in_bazel(self):
        root = workspace({
            "lib/BUILD.bazel": RUST + 'rust_library(name = "core", srcs = ["src/lib.rs"])\n',
            "lib/src/lib.rs": "",
        })
        _, text = star(root, "lib")
        self.assertIn('visibility = ["private"]', text)

    def test_package_default_visibility_and_labels(self):
        root = workspace({
            "lib/BUILD.bazel": RUST
            + 'package(default_visibility = ["//visibility:public"])\n'
            + 'rust_library(name = "core", srcs = ["src/lib.rs"])\n'
            + 'rust_library(name = "extra", srcs = ["src/lib.rs"], visibility = ["//app:__subpackages__"])\n',
            "lib/src/lib.rs": "",
            "app/BUILD.bazel": RUST + 'rust_binary(name = "app", srcs = ["main.rs"], deps = ["//lib:core", "//lib:extra"])\n',
            "app/main.rs": "",
        })
        _, lib = star(root, "lib")
        self.assertNotIn("visibility", lib.split("extra")[0])
        self.assertIn('visibility = ["subtree:app"]', lib)
        _, app = star(root, "app")
        self.assertIn('"lib/core",\n        "lib/extra"', app)
        self.assertIn('crate_root = "main.rs"', app)

    def test_package_groups_expand_into_visibility(self):
        root = workspace({
            "BUILD.bazel": 'package_group(name = "clients", packages = ["//app", "//tools/..."], includes = [":tests"])\n'
            + 'package_group(name = "tests", packages = ["//qa/..."])\n'
            + 'package_group(name = "nobody", packages = [])\n'
            + 'package_group(name = "not_legacy", packages = ["//...", "-//legacy/..."])\n',
            "lib/BUILD.bazel": RUST
            + 'rust_library(name = "core", srcs = ["lib.rs"], visibility = ["//:clients"])\n'
            + 'rust_library(name = "sealed", srcs = ["lib.rs"], visibility = ["//:nobody"])\n'
            + 'rust_library(name = "open", srcs = ["lib.rs"], visibility = ["//:not_legacy"])\n',
            "lib/lib.rs": "",
        })
        migration, text = star(root, "lib")
        core, sealed, open_ = text.split("rust_library(")[1:]
        self.assertIn('visibility = [\n        "package:app",\n        "subtree:tools",\n        "subtree:qa",\n    ]', core)
        self.assertIn('visibility = ["private"]', sealed)
        self.assertNotIn("visibility", open_)
        unsupported = messages(migration, "unsupported")
        self.assertTrue(any("excludes `//legacy/...`" in m and "target is public" in m for m in unsupported))
        self.assertFalse(any("package_group" in m for m in messages(migration, "dropped")))

    def test_select_maps_platform_conditions_and_reports_config_settings(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'rust_library(name = "a", srcs = ["lib.rs"], visibility = ["//visibility:public"], deps = select({\n'
            + '    "@platforms//os:macos": [":mac"],\n'
            + '    "//:fast": [":fast"],\n'
            + '    "//conditions:default": [],\n'
            + "}))\n"
            + 'rust_library(name = "mac", srcs = ["lib.rs"])\n',
            "a/lib.rs": "",
        })
        migration, text = star(root, "a")
        self.assertIn('select({\n        "macos": ["./mac"],\n        "default": [],\n    })', text)
        self.assertTrue(any("`//:fast` is not a config_setting" in m for m in messages(migration, "unsupported")))

    def test_select_sums_keep_their_bazel_shape(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'rust_library(name = "a", srcs = ["lib.rs"], deps = [":base"] + select({\n'
            + '    "@platforms//os:macos": [":mac"],\n'
            + '    "//conditions:default": [],\n'
            + '}) + select({"@platforms//os:linux": [":linux"], "//conditions:default": []}))\n'
            + 'rust_library(name = "base", srcs = ["lib.rs"])\n'
            + 'rust_library(name = "mac", srcs = ["lib.rs"])\n'
            + 'rust_library(name = "linux", srcs = ["lib.rs"])\n',
            "a/lib.rs": "",
        })
        migration, text = star(root, "a")
        self.assertIn(
            'deps = ["./base"] + select({\n        "macos": ["./mac"],\n        "default": [],\n    })'
            ' + select({\n        "linux": ["./linux"],\n        "default": [],\n    }),',
            text,
        )
        self.assertEqual(messages(migration, "unsupported"), [])

    def test_c_library_keeps_selects_on_files_and_options(self):
        root = workspace({
            "BUILD.bazel": 'config_setting(name = "release", define_values = {"mode": "release"})\n',
            "c/BUILD.bazel": 'cc_library(name = "c", srcs = ["a.c"] + select({"//:release": ["fast.c"], "//conditions:default": []}),\n'
            + '    hdrs = select({"//:release": ["fast.h"], "//conditions:default": ["a.h"]}),\n'
            + '    copts = ["-Wall"], local_defines = select({"//:release": ["FAST"], "//conditions:default": []}))\n'
            + 'cc_library(name = "p", srcs = select({"//:release": ["p.h", "p.c"], "//conditions:default": ["p.c"]}))\n',
            "c/a.c": "", "c/fast.c": "", "c/a.h": "", "c/fast.h": "", "c/p.c": "", "c/p.h": "",
        })
        migration, text = star(root, "c")
        self.assertIn('srcs = ["a.c"] + select({\n        "release": ["fast.c"],\n        "default": [],\n    }),', text)
        self.assertIn('hdrs = select({\n        "release": ["fast.h"],\n        "default": ["a.h"],\n    }),', text)
        self.assertIn('copts = ["-Wall"] + select({\n        "release": ["-DFAST"],\n        "default": [],\n    }),', text)
        self.assertIn('srcs = select({\n        "release": [\n            "p.h",\n            "p.c",\n        ],\n        "default": ["p.c"],\n    }),', text)
        self.assertEqual(messages(migration, "unsupported"), [])

    def test_config_settings_become_select_tokens_with_their_bazel_flags(self):
        root = workspace({
            ".bazelrc": "build:rel --define=mode=release --jobs=4\n",
            "BUILD.bazel": 'config_setting(name = "release", define_values = {"mode": "release"})\n'
            + 'config_setting(name = "linux_x64", constraint_values = ["@platforms//cpu:x86_64", "@platforms//os:linux"])\n',
            "a/BUILD.bazel": RUST
            + 'config_setting(name = "release", values = {"compilation_mode": "opt"})\n'
            + 'rust_library(name = "a", srcs = ["lib.rs"], crate_features = select({\n'
            + '    "//:release": ["fast"],\n'
            + '    "//:linux_x64": ["simd"],\n'
            + '    "//conditions:default": [],\n'
            + "}), rustc_flags = select({\"//:release\": [\"-O\"], \"//conditions:default\": []}))\n",
            "a/lib.rs": "",
        })
        migration, text = star(root, "a")
        self.assertIn('"release": ["fast"],\n        "linux-x86_64": ["simd"],\n        "default": [],', text)
        self.assertIn('rustc_flags = select({\n        "release": ["-O"],\n        "default": [],\n    }),', text)
        changed = messages(migration, "changed")
        self.assertTrue(any("`--define=mode=release`" in m and "`--config token=release`" in m for m in changed))
        self.assertTrue(any("built-in select token `linux-x86_64`" in m for m in changed))
        self.assertIn("Where Bazel ran `bazel build --config=rel`, run Struo with `--config token=release`.", changed)
        unsupported = messages(migration, "unsupported")
        self.assertTrue(any("`//a:release` and `//:release` both become select token `release`" in m for m in unsupported))
        self.assertTrue(any("['--jobs=4'] are not migrated" in m for m in unsupported))

    def test_glob_excludes_are_kept_as_written(self):
        root = workspace({
            "a/BUILD.bazel": RUST + 'rust_library(name = "a", srcs = glob(["src/**/*.rs"], exclude = ["src/gen/**"]))\n',
            "a/src/lib.rs": "",
            "a/src/gen/x.rs": "",
            "c/BUILD.bazel": 'cc_library(name = "c", srcs = glob(["*.c", "*.h"], exclude = ["old*"]), hdrs = ["api.h"])\n',
            "c/new.c": "",
        })
        _, rust = star(root, "a")
        self.assertIn('srcs = glob(["src/**/*.rs"], exclude = ["src/gen/**"])', rust)
        self.assertNotIn("srcs_exclude", rust)
        migration, c = star(root, "c")
        # Private headers stay in `srcs`, where c_library keeps them private.
        self.assertIn('srcs = glob([\n        "*.c",\n        "*.h",\n    ], exclude = ["old*"]),', c)
        self.assertIn('hdrs = ["api.h"]', c)
        self.assertNotIn("header_globs", c)
        self.assertFalse(messages(migration, "unsupported"))

    def test_sum_where_a_glob_exclude_would_drop_listed_files_is_flagged(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'rust_library(name = "a", srcs = ["src/gen.rs"] + glob(["src/*.rs"], exclude = ["src/gen.rs"]))\n'
            + 'rust_library(name = "b", srcs = ["src/lib.rs"] + glob(["src/x/*.rs"], exclude = ["src/x/old.rs"]))\n',
            "a/src/lib.rs": "",
        })
        migration, text = star(root, "a")
        self.assertTrue(any("`srcs` adds paths that the glob's exclude would drop" in m for m in messages(migration, "unsupported")))
        self.assertIn('glob([\n        "src/lib.rs",\n        "src/x/*.rs",\n    ], exclude = ["src/x/old.rs"])', text)

    def test_genrule_chain_feeds_a_c_library_through_srcs(self):
        root = workspace({
            "tools/BUILD.bazel": 'genrule(name = "tmpl", srcs = ["t.in"], outs = ["t.txt"], cmd = "cp $< $@")\n'
            + 'genrule(name = "gen", srcs = [":tmpl"], outs = ["gen.h"], tools = ["//app:count"],'
            + ' cmd_bash = "$(location //app:count) $(location :tmpl) > $@ && echo $$HOME", message = "Gen",'
            + ' visibility = ["//visibility:public"])\n',
            "tools/t.in": "",
            "app/BUILD.bazel": RUST
            + 'rust_binary(name = "count", srcs = ["main.rs"], visibility = ["//visibility:public"])\n'
            + 'cc_library(name = "lib", srcs = ["lib.c", "//tools:gen"])\n'
            + 'filegroup(name = "files", srcs = ["lib.c", "//tools:gen.h"])\n',
            "app/main.rs": "",
            "app/lib.c": "",
        })
        migration, tools = star(root, "tools")
        self.assertIn('srcs = ["./tmpl"]', tools)
        self.assertIn('tools = ["app/count"]', tools)
        self.assertIn('cmd_bash = "$(location app/count) $(location ./tmpl) > $@ && echo $$HOME"', tools)
        self.assertTrue(any("`message`" in m for m in messages(migration, "dropped")))
        _, app = star(root, "app")
        self.assertIn('c_library(\n    name = "lib",\n    srcs = [\n        "lib.c",\n        "tools/gen",\n    ]', app)
        # A genrule's output file names the genrule that writes it.
        self.assertIn('"tools/gen",\n    ],\n    visibility = ["private"],\n)', app.split("filegroup(")[1] + ")")
        self.assertEqual(messages(migration, "unsupported"), [])

    def test_executable_genrule_keeps_both_commands_and_rewrites_each(self):
        root = workspace({
            "a/BUILD.bazel": 'genrule(name="text", outs=["a.txt"], cmd="echo hello > $@")\n'
            + 'genrule(name="tool", srcs=[":text"], outs=["script"], executable=True, '
            + 'cmd="cat $(location :text) > $@", cmd_bash="cat $(execpath :text) > $@")\n',
        })
        migration, text = star(root, "a")
        self.assertIn('executable = True', text)
        self.assertIn('cmd = "cat $(location ./text) > $@"', text)
        self.assertIn('cmd_bash = "cat $(execpath ./text) > $@"', text)
        self.assertEqual(messages(migration, "unsupported"), [])
        self.assertEqual(messages(migration, "dropped"), [])

    def test_rust_sources_from_a_genrule_name_the_genrule(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'genrule(name = "gen", outs = ["gen.rs"], cmd = "echo > $@")\n'
            + 'rust_library(name = "lib", srcs = [":gen"])\n'
            + 'rust_library(name = "mixed", srcs = ["lib.rs", "gen.rs"])\n',
            "a/lib.rs": "",
        })
        migration, text = star(root, "a")
        # rules_rust takes a lone source as the crate root, here the
        # genrule's output.
        self.assertIn('name = "lib",\n    srcs = ["./gen"],\n    crate_root = "gen.rs",', text)
        self.assertIn('name = "mixed",\n    srcs = [\n        "lib.rs",\n        "./gen",\n    ],\n    crate_root = "lib.rs",', text)
        self.assertEqual(messages(migration, "unsupported"), [])

    def test_alias_and_test_suite(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'rust_test(name = "one", srcs = ["one.rs"], size = "small", tags = ["fast"])\n'
            + 'rust_test(name = "two", srcs = ["two.rs"])\n'
            + 'test_suite(name = "listed", tests = [":one", "//a:two"])\n'
            + 'test_suite(name = "all")\n'
            + 'test_suite(name = "small", tags = ["small", "-flaky"])\n'
            + 'alias(name = "first", actual = ":one")\n',
            "a/one.rs": "",
            "a/two.rs": "",
        })
        migration, text = star(root, "a")
        self.assertIn('test_suite(\n    name = "listed",\n    tests = [\n        "./one",\n        "./two",\n    ]', text)
        # Struo's test_suite takes the package's tests when `tests` is empty,
        # and filters them by labels, as Bazel does with tags.
        self.assertIn('test_suite(\n    name = "all",\n    visibility', text)
        self.assertIn('test_suite(\n    name = "small",\n    tags = [\n        "small",\n        "-flaky",\n    ],', text)
        self.assertIn('size = "small",', text)
        self.assertIn('labels = ["fast"],', text)
        self.assertNotIn('labels = ["medium"],', text)
        self.assertIn('alias(\n    name = "first",\n    actual = "./one",', text)
        self.assertEqual(messages(migration, "unsupported"), [])

    def test_unknown_macro_is_kept_as_comment_and_its_dependents_reported(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'load("//tools:defs.bzl", "my_lib")\n'
            + 'my_lib(name = "gen")\n'
            + 'rust_binary(name = "bin", srcs = ["main.rs"], deps = [":gen"], fancy = 1)\n',
            "a/main.rs": "",
        })
        migration, text = star(root, "a")
        self.assertIn('# my_lib(name = "gen")', text)
        unsupported = messages(migration, "unsupported")
        self.assertTrue(any("from `//tools:defs.bzl`" in m for m in unsupported))
        self.assertTrue(any("names `a/gen`, which was not migrated" in m for m in unsupported))
        self.assertTrue(any("Attribute `fancy`" in m for m in unsupported))

    def test_test_of_binary_crate_compiles_its_sources_and_deps(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'rust_binary(name = "tool", srcs = ["src/main.rs"], deps = ["//b"])\n'
            + 'rust_test(name = "tool_test", crate = ":tool", size = "small", tags = ["unit"])\n',
            "a/src/main.rs": "",
            "b/BUILD.bazel": RUST + 'rust_library(name = "b", srcs = ["lib.rs"], visibility = ["//visibility:public"])\n',
            "b/lib.rs": "",
        })
        _, text = star(root, "a")
        test = text.split("rust_test(")[1]
        self.assertIn('srcs = ["src/main.rs"]', test)
        self.assertIn('crate_root = "src/main.rs"', test)
        self.assertIn('deps = ["b/b"]', test)
        self.assertIn("timeout_ms = 60000", test)
        self.assertIn('labels = ["unit"]', test)

    def test_test_of_library_crate_names_the_library(self):
        root = workspace({
            "a/BUILD.bazel": RUST
            + 'rust_library(name = "a", srcs = ["src/lib.rs"], deps = ["//b"], crate_features = ["x"])\n'
            + 'rust_test(name = "a_test", crate = ":a", srcs = ["src/extra.rs"], deps = ["//c"])\n',
            "a/src/lib.rs": "",
            "a/src/extra.rs": "",
            "b/BUILD.bazel": RUST + 'rust_library(name = "b", srcs = ["lib.rs"], visibility = ["//visibility:public"])\n',
            "b/lib.rs": "",
            "c/BUILD.bazel": RUST + 'rust_library(name = "c", srcs = ["lib.rs"], visibility = ["//visibility:public"])\n',
            "c/lib.rs": "",
        })
        migration, text = star(root, "a")
        test = text.split("rust_test(")[1]
        self.assertIn('crate = "./a"', test)
        self.assertIn('srcs = ["src/extra.rs"]', test)
        self.assertIn('deps = ["c/c"]', test)
        self.assertNotIn("b/b", test)
        self.assertNotIn("crate_features", test)
        self.assertNotIn("crate_root", test)
        self.assertFalse(any("`crate =" in m for m in messages(migration, "changed")))

    def test_c_header_prefixes_and_textual_headers_carry_over(self):
        root = workspace({
            "c/BUILD.bazel": 'cc_library(name = "c", srcs = ["a.c", "private.h"], hdrs = ["include/c/a.h"],\n'
            + '    textual_hdrs = ["a.inc"], strip_include_prefix = "include", include_prefix = "vendor")\n',
            "c/a.c": "", "c/private.h": "", "c/include/c/a.h": "", "c/a.inc": "",
        })
        migration, text = star(root, "c")
        self.assertIn('srcs = [\n        "a.c",\n        "private.h",\n    ],', text)
        self.assertIn('hdrs = ["include/c/a.h"]', text)
        self.assertIn('textual_hdrs = ["a.inc"]', text)
        self.assertIn('strip_include_prefix = "include"', text)
        self.assertIn('include_prefix = "vendor"', text)
        self.assertEqual(messages(migration, "unsupported"), [])
        self.assertFalse(any("header" in m for m in messages(migration, "changed")))

    def test_build_scripts_become_the_build_script_of_their_crate(self):
        root = workspace({
            "MODULE.bazel": 'bazel_dep(name = "rules_rust", version = "0.75.0")\n',
            "r/BUILD.bazel": 'load("@rules_rust//cargo:defs.bzl", "cargo_build_script")\n'
            + 'load("@rules_rust//rust:defs.bzl", "rust_library", "rust_test")\n'
            + 'cargo_build_script(name = "bs", srcs = ["build.rs"], deps = [":helper"])\n'
            + 'rust_library(name = "helper", srcs = ["helper.rs"])\n'
            + 'rust_library(name = "lib", srcs = ["src/lib.rs"], deps = [":bs"])\n'
            + 'rust_test(name = "lib_test", crate = ":lib")\n'
            + 'cargo_build_script(name = "env_bs", srcs = ["build.rs"], build_script_env = {"A": "1"})\n',
            "r/build.rs": "fn main() {}\n",
            "r/helper.rs": "",
            "r/src/lib.rs": "",
        })
        migration, text = star(root, "r")
        self.assertIn('name = "lib",\n    srcs = ["src/lib.rs"],\n    build_script = "build.rs",\n    dependencies = {\n        "build_deps": ["./helper"],\n    },', text)
        self.assertIn("# migrate-to-struo: folded. Became `build_script`", text)
        self.assertIn('name = "lib_test",\n    crate = "./lib",', text)
        self.assertIn("Became `build_script` and `build_deps`", "\n".join(messages(migration, "changed")))
        unsupported = messages(migration, "unsupported")
        self.assertEqual(len(unsupported), 1, unsupported)
        self.assertIn("`cargo_build_script` sets `build_script_env`", unsupported[0])

    def test_platform_child_overrides_only_matching_settings_across_packages(self):
        root = workspace({
            "base/BUILD.bazel": 'constraint_setting(name="libc")\n'
            + 'constraint_value(name="glibc", constraint_setting=":libc")\n'
            + 'platform(name="base", constraint_values=["@platforms//os:linux", "@platforms//cpu:aarch64", ":glibc"])\n',
            "BUILD.bazel": 'constraint_value(name="musl", constraint_setting="//base:libc")\n'
            + 'platform(name="x64", parents=["//base:base"], constraint_values=["@platforms//cpu:x86_64"])\n'
            + 'platform(name="child", parents=[":x64"], constraint_values=[":musl"])\n',
        })
        migration, top = star(root, "")
        self.assertIn('platform(\n    name = "child",\n    parents = ["x64"],\n    constraints = {\n        "//base:libc": "musl",\n    },\n)', top)
        self.assertIn('platform(\n    name = "x64",\n    parents = ["base"],\n    arch = "x86_64",\n)', top)
        self.assertIn('platform(\n    name = "base",\n    os = "linux",\n    arch = "aarch64",\n    constraints = {\n        "//base:libc": "glibc",\n    },\n)', top)
        self.assertEqual(messages(migration, "unsupported"), [])

    def test_same_named_platforms_and_settings_keep_package_identity(self):
        root = workspace({
            ".bazelrc": "build:b --platforms=//b:base\n",
            "a/BUILD": 'constraint_setting(name="abi")\n'
            + 'constraint_value(name="one", constraint_setting=":abi")\n'
            + 'platform(name="base", parents=["//b:base"], constraint_values=[":one"])\n',
            "b/BUILD": 'constraint_setting(name="abi")\n'
            + 'constraint_value(name="two", constraint_setting=":abi")\n'
            + 'platform(name="base", constraint_values=[":two"])\n',
        })
        migration, top = star(root, "")
        self.assertIn('name = "a.base",\n    parents = ["b.base"]', top)
        self.assertIn('name = "b.base"', top)
        self.assertIn('"//a:abi": "one"', top)
        self.assertIn('"//b:abi": "two"', top)
        self.assertIn("Where Bazel ran `bazel build --config=b`, run Struo with `--config platform=b.base`.", messages(migration, "changed"))
        self.assertEqual(messages(migration, "unsupported"), [])

    def test_invalid_platform_parents_are_reported_instead_of_guessed(self):
        root = workspace({"BUILD.bazel": 'platform(name="a", parents=[":b"])\n'
                          + 'platform(name="b", parents=[":a"])\n'
                          + 'platform(name="bad", parents=[":missing"])\n'
                          + 'platform(name="multiple", parents=[":a", ":b"])\n'
                          + 'platform(name="bad_child", parents=[":bad"])\n'
                          + 'platform(name="duplicate", constraint_values=["@platforms//os:linux", "@platforms//os:ios"])\n'})
        migration, top = star(root, "")
        self.assertNotIn("platform(", top)
        errors = messages(migration, "unsupported")
        self.assertEqual(len(errors), 6)
        self.assertIn("cycle", errors[0])
        self.assertIn(":missing", errors[2])
        self.assertIn("one platform parent", errors[3])
        self.assertIn(":missing", errors[4])
        self.assertIn("multiple values", errors[5])

    def test_flags_settings_platforms_and_compatibility(self):
        skylib = 'load("@bazel_skylib//rules:common_settings.bzl", "bool_flag", "string_flag")\n'
        root = workspace({
            "MODULE.bazel": 'bazel_dep(name = "bazel_skylib", version = "1.9.0")\n',
            ".bazelrc": "build:opt --//flags:mode=opt --//flags:lto\nbuild:arm --platforms=//:arm\n",
            "flags/BUILD.bazel": skylib
            + 'string_flag(name = "mode", build_setting_default = "fast", values = ["fast", "opt"])\n'
            + 'bool_flag(name = "lto", build_setting_default = False)\n'
            + 'config_setting(name = "linux_opt", flag_values = {":mode": "opt", ":lto": "True"},\n'
            + '    constraint_values = ["@platforms//os:linux", "//libc:musl"])\n',
            "libc/BUILD.bazel": 'constraint_setting(name = "libc")\nconstraint_value(name = "musl", constraint_setting = ":libc")\n',
            "BUILD.bazel": 'platform(name = "arm", constraint_values = ["@platforms//os:linux", "@platforms//cpu:aarch64", "//libc:musl"])\n',
            "c/BUILD.bazel": 'cc_library(name = "c", srcs = ["a.c"], copts = select({"//flags:linux_opt": ["-O2"], "//conditions:default": []}),\n'
            + '    target_compatible_with = select({"@platforms//os:linux": [], "//conditions:default": ["@platforms//:incompatible"]}))\n'
            + 'cc_library(name = "m", srcs = ["a.c"], target_compatible_with = ["//libc:musl"])\n',
            "c/a.c": "",
        })
        migration, top = star(root, "")
        self.assertIn('string_flag(\n    name = "mode",\n    build_setting_default = "fast",\n    values = [\n        "fast",\n        "opt",\n    ],\n)', top)
        self.assertIn('bool_flag(\n    name = "lto",\n    build_setting_default = False,\n)', top)
        self.assertIn('config_setting(\n    name = "linux_opt",\n    match_all = [\n        "linux",\n        "musl",\n        "mode=opt",\n        "lto=true",\n    ],\n)', top)
        self.assertIn('platform(\n    name = "arm",\n    os = "linux",\n    arch = "aarch64",\n    constraints = {\n        "//libc:libc": "musl",\n    },\n)', top)
        self.assertLess(top.index("bool_flag("), top.index("config_setting("))
        _, c = star(root, "c")
        self.assertIn('"linux_opt": ["-O2"]', c)
        self.assertIn('target_compatible_with = select({\n        "linux": [],\n        "default": ["incompatible"],\n    }),', c)
        self.assertIn('target_compatible_with = ["musl"]', c)
        self.assertEqual(messages(migration, "unsupported"), [])
        changed = messages(migration, "changed")
        self.assertIn("Where Bazel ran `bazel build --config=opt`, run Struo with `--config lto=true --config mode=opt`.", changed)
        self.assertIn("Where Bazel ran `bazel build --config=arm`, run Struo with `--config platform=arm`.", changed)

    def test_writes_a_copy_and_leaves_the_original_untouched(self):
        root = workspace({
            "a/BUILD.bazel": RUST + 'rust_library(name = "a", srcs = ["lib.rs"])\n',
            "a/lib.rs": "",
        })
        before = {p: p.read_bytes() for p in root.rglob("*") if p.is_file()}
        out = Path(tempfile.mkdtemp()) / "out"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main([str(root), "--out", str(out)]), 0)
        self.assertEqual(before, {p: p.read_bytes() for p in root.rglob("*") if p.is_file()})
        self.assertTrue((out / "a/struo.star").exists())
        self.assertTrue((out / "a/BUILD.bazel").exists())
        self.assertTrue((out / "MIGRATION.md").exists())

    def test_refuses_to_overwrite_struo_files(self):
        root = workspace({
            "a/BUILD.bazel": RUST + 'rust_library(name = "a", srcs = ["lib.rs"])\n',
            "a/lib.rs": "",
            "a/struo.star": "keep me\n",
        })
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            main([str(root), "--in-place"])
        self.assertEqual((root / "a/struo.star").read_text(), "keep me\n")


if __name__ == "__main__":
    unittest.main()
