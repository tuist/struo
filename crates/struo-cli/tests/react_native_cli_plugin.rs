#![cfg(unix)]

#[path = "support/javascript_packages.rs"]
mod javascript_packages;

use std::os::unix::fs::MetadataExt;
use std::process::{Command, Output};

// Mirrors the React Native 0.86 install layout: `react-native` no longer pulls
// in `@react-native-community/cli`, so `react-native/cli.js` only prints the
// missing-CLI notice, and the `bundle` and `start` commands live in
// `@react-native/community-cli-plugin`.
const INSTALL: &str = r#"const fs = require('fs');
const write = (path, contents) => {
  fs.mkdirSync(require('path').dirname(path), {recursive: true});
  fs.writeFileSync(path, contents);
};
write('node_modules/react-native/package.json', JSON.stringify({
  name: 'react-native',
  version: '0.86.0',
  dependencies: {'@react-native/community-cli-plugin': '0.86.0'},
}));
write('node_modules/react-native/cli.js', `
console.error("react-native depends on @react-native-community/cli for cli commands.");
process.exit(1);
`);
write('node_modules/@react-native/community-cli-plugin/package.json', JSON.stringify({
  name: '@react-native/community-cli-plugin',
  version: '0.86.0',
  exports: {'.': './dist/index.js', './package.json': './package.json'},
}));
write('node_modules/@react-native/community-cli-plugin/dist/index.js', `
const fs = require('fs');
const path = require('path');
const checkContext = ctx => {
  if (!fs.existsSync(path.join(ctx.reactNativePath, 'package.json'))) throw new Error('bad reactNativePath');
  if (!ctx.platforms.ios || !ctx.platforms.android) throw new Error('missing platforms');
};
exports.bundleCommand = {
  name: 'bundle',
  options: [
    {name: '--entry-file <path>'},
    {name: '--platform <string>', default: 'ios'},
    {name: '--dev [boolean]', parse: val => val !== 'false', default: true},
    {name: '--minify [boolean]', parse: val => val !== 'false'},
    {name: '--bundle-output <string>'},
    {name: '--sourcemap-output <string>'},
    {name: '--assets-dest <string>'},
    {name: '--reset-cache', default: false},
    {name: '--max-workers <number>', parse: Number},
    {name: '--config <string>', parse: val => path.resolve(val)},
    {name: '--resolver-option <string...>', parse: (val, previous = []) => previous.concat([val])},
  ],
  func: async (_argv, ctx, args) => {
    checkContext(ctx);
    if (!fs.existsSync(path.resolve(ctx.root, args.entryFile))) throw new Error('bad root or entry');
    if (!fs.existsSync(args.config)) throw new Error('missing config');
    const entry = fs.readFileSync(path.resolve(ctx.root, args.entryFile), 'utf8');
    if (entry.includes('withAsset')) fs.writeFileSync(path.join(args.assetsDest, 'old.png'), 'asset');
    fs.writeFileSync(args.bundleOutput, JSON.stringify({
      platform: args.platform,
      dev: args.dev,
      minify: args.minify,
      resetCache: args.resetCache,
      entry,
      resolverOption: args.resolverOption,
      maxWorkers: args.maxWorkers,
      tmpdir: require('os').tmpdir(),
    }));
    fs.writeFileSync(args.sourcemapOutput, '{}');
  },
};
exports.startCommand = {
  name: 'start',
  options: [
    {name: '--port <number>', parse: Number},
    {name: '--host <string>', default: ''},
    {name: '--projectRoot <path>', parse: val => path.resolve(val)},
    {name: '--reset-cache, --resetCache'},
    {name: '--config <string>', parse: val => path.resolve(val)},
    {name: '--no-interactive'},
    {name: '--client-logs', default: false},
  ],
  func: async (_argv, ctx, args) => {
    checkContext(ctx);
    if (!fs.existsSync(args.config)) throw new Error('missing config');
    fs.writeFileSync(path.join(args.projectRoot, 'start.json'), JSON.stringify({
      reactNativeVersion: ctx.reactNativeVersion,
      port: args.port,
      host: args.host,
      resetCache: args.resetCache,
      interactive: args.interactive,
      clientLogs: args.clientLogs,
    }));
  },
};
`);
"#;

struct Workspace {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
}

const LOCK: &str = r#"{"lockfileVersion":3,"packages":{"node_modules/react-native":{"version":"0.86.0"},"node_modules/hermes-compiler":{"version":"0.14.0"}}}"#;

impl Workspace {
    fn new(targets: &str) -> Self {
        Self::with_install(LOCK, INSTALL, targets)
    }

    fn with_install(lock: &str, install: &str, targets: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let node = Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .expect("Node.js required for React Native CLI plugin regression");
        assert!(node.status.success(), "{node:?}");
        let node = String::from_utf8(node.stdout).unwrap().trim().to_string();
        for (path, contents) in [
            ("package.json", "{}\n"),
            ("package-lock.json", lock),
            ("install.js", install),
            (
                "index.js",
                "export default function App() { return null }\n",
            ),
        ] {
            std::fs::write(root.path().join(path), contents).unwrap();
        }
        let output = Command::new(&node)
            .arg("install.js")
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let lock: serde_json::Value = serde_json::from_str(lock).unwrap();
        for (path, entry) in lock["packages"].as_object().unwrap() {
            let directory = root.path().join(path);
            if !directory.join("package.json").exists() {
                std::fs::create_dir_all(&directory).unwrap();
                let name = path.strip_prefix("node_modules/").unwrap();
                std::fs::write(
                    directory.join("package.json"),
                    serde_json::json!({"name":name,"version":entry["version"]}).to_string(),
                )
                .unwrap();
            }
        }
        javascript_packages::seal_npm_tree(root.path());
        std::fs::remove_file(root.path().join("install.js")).unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            format!(
                r#"
react_native_dependencies(
    name = "Dependencies",
    resolver_inputs = ["package.json", "package-lock.json"],
)
{targets}
"#,
                targets = targets.replace("{node}", &format!("{node:?}")),
            ),
        )
        .unwrap();
        Self {
            root,
            home: tempfile::tempdir().unwrap(),
        }
    }

    fn struo(&self, args: &[&str]) -> Output {
        let output = self.struo_unchecked(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn struo_unchecked(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_struo"))
            .arg("-C")
            .arg(self.root.path())
            .args(["--memory-limit", "6GiB"])
            .args(args)
            .env("HOME", self.home.path())
            .env("XDG_CACHE_HOME", self.home.path().join("cache"))
            .env("XDG_CONFIG_HOME", self.home.path().join("config"))
            .env("XDG_DATA_HOME", self.home.path().join("data"))
            .env("XDG_STATE_HOME", self.home.path().join("state"))
            .env("STRUO_CACHE_PROVIDER", "local")
            .env("STRUO_CHANGE_TRACKER", "0")
            .output()
            .unwrap()
    }

    fn read_json(&self, path: &str) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(self.root.path().join(path)).unwrap())
            .unwrap()
    }
}

#[test]
fn bundle_runs_metro_through_community_cli_plugin_without_community_cli() {
    let workspace = Workspace::new(
        r#"
react_native_bundle(
    name = "Bundle",
    srcs = ["index.js"],
    deps = ["./Dependencies"],
    platform = "android",
    hermes = False,
    node = {node},
    bundle_args = ["--resolver-option", "a=1", "--resolver-option", "b=2"],
)
"#,
    );
    workspace.struo(&["build", "Bundle"]);
    let mut bundle = workspace.read_json(".struo/out/Bundle/bundle/main.jsbundle");
    // Metro keeps its cache under `os.tmpdir()` and `--reset-cache` clears it,
    // so a shared host temporary directory lets concurrent bundles wipe each
    // other's cache.
    let tmpdir = bundle["tmpdir"].take();
    let tmpdir = std::path::Path::new(tmpdir.as_str().unwrap());
    let private = std::path::Path::new(".struo/tmp/analysis/Bundle/tmp");
    assert!(
        tmpdir == workspace.root.path().join(private)
            || tmpdir == workspace.root.path().canonicalize().unwrap().join(private),
        "Metro temporary directory {} is not the target's private directory",
        tmpdir.display(),
    );
    bundle.as_object_mut().unwrap().remove("tmpdir");
    assert_eq!(
        bundle,
        serde_json::json!({
            "platform": "android",
            "dev": false,
            "minify": true,
            "resetCache": true,
            "entry": "export default function App() { return null }\n",
            "resolverOption": ["a=1", "b=2"],
            // Metro otherwise starts a worker per core, whatever memory the
            // action reserved.
            "maxWorkers": 4,
        })
    );
}

#[test]
fn bundle_cleans_removed_assets_on_rebuild_and_cache_restore() {
    let workspace = Workspace::new(
        r#"
react_native_bundle(
    name = "Bundle",
    srcs = ["index.js"],
    deps = ["./Dependencies"],
    platform = "android",
    hermes = False,
    node = {node},
)
"#,
    );
    let entry = workspace.root.path().join("index.js");
    let asset = workspace
        .root
        .path()
        .join(".struo/out/Bundle/assets/old.png");
    let without_asset = std::fs::read(&entry).unwrap();
    workspace.struo(&["build", "Bundle"]);
    assert!(!asset.exists());

    std::fs::write(&entry, "export default function withAsset() {}\n").unwrap();
    workspace.struo(&["build", "Bundle"]);
    assert_eq!(std::fs::read(&asset).unwrap(), b"asset");
    let old_asset = std::fs::File::open(&asset).unwrap();
    workspace.struo(&["build", "Bundle"]);
    assert_eq!(
        std::fs::metadata(&asset).unwrap().ino(),
        old_asset.metadata().unwrap().ino(),
        "a warm cache hit must not remove an unchanged asset"
    );

    std::fs::write(&entry, &without_asset).unwrap();
    let restored = workspace.struo(&["-vv", "build", "Bundle"]);
    assert!(
        !asset.exists(),
        "restoring an empty assets directory must replace the old one"
    );
    let restored = String::from_utf8_lossy(&restored.stderr);
    assert!(
        restored.lines().any(|line| {
            line.contains("completed cacheable declared graph action")
                && line.contains("Bundle:metro-bundle")
                && line.contains("hit")
        }),
        "{restored}"
    );

    std::fs::write(&entry, "export default function withAsset() {}\n").unwrap();
    workspace.struo(&["build", "Bundle"]);
    assert_eq!(std::fs::read(&asset).unwrap(), b"asset");

    let edit = "export default function edited() {}\n";
    std::fs::write(&entry, edit).unwrap();
    workspace.struo(&["build", "Bundle"]);
    assert!(
        !asset.exists(),
        "Metro must start with an empty assets directory on a miss"
    );
    assert_eq!(
        workspace.read_json(".struo/out/Bundle/bundle/main.jsbundle")["entry"],
        edit
    );
}

#[test]
fn bundle_rejects_max_workers_in_bundle_args() {
    let workspace = Workspace::new(
        r#"
react_native_bundle(
    name = "Bundle",
    srcs = ["index.js"],
    deps = ["./Dependencies"],
    platform = "android",
    hermes = False,
    node = {node},
    bundle_args = ["--max-workers=16"],
)
"#,
    );
    let output = workspace.struo_unchecked(&["build", "Bundle"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("set `max_workers` instead"), "{stderr}");
}

#[test]
fn metro_starts_through_community_cli_plugin_without_community_cli() {
    let workspace = Workspace::new(
        r#"
react_native_metro(
    name = "Metro",
    srcs = ["index.js"],
    deps = ["./Dependencies"],
    port = 8099,
    reset_cache = True,
    node = {node},
)
"#,
    );
    workspace.struo(&["run", "Metro"]);
    assert_eq!(
        workspace.read_json("start.json"),
        serde_json::json!({
            "reactNativeVersion": "0.86.0",
            "port": 8099,
            "host": "127.0.0.1",
            "resetCache": true,
            "interactive": false,
            "clientLogs": false,
        })
    );
}

#[test]
fn pnpm_member_metro_watches_virtual_store_and_workspace_sources() {
    let install = INSTALL.to_owned()
        + r#"
write('node_modules/@react-native/metro-config/package.json', JSON.stringify({name:'@react-native/metro-config',version:'0.86.0',main:'index.js'}));
write('node_modules/@react-native/metro-config/index.js', 'exports.getDefaultConfig = () => ({}); exports.mergeConfig = (...configs) => Object.assign({}, ...configs);');
const plugin = 'node_modules/@react-native/community-cli-plugin/dist/index.js';
fs.writeFileSync(plugin, fs.readFileSync(plugin, 'utf8').replaceAll("if (!fs.existsSync(args.config)) throw new Error('missing config');", `
const config = require(args.config);
const roots = [config.projectRoot, ...config.watchFolders].map(root => path.resolve(root));
const load = require('node:module').createRequire(path.join(process.cwd(), 'package.json'));
for (const specifier of ['react-native/package.json', 'local']) {
  const file = fs.realpathSync(load.resolve(specifier));
  if (!roots.some(root => file === root || file.startsWith(root + path.sep))) throw new Error('Metro cannot watch ' + specifier + ': ' + file);
}
if (!config.watchFolders.includes('user-watch-folder')) throw new Error('Lost user watchFolders');
`));
"#;
    let workspace = Workspace::with_install(
        LOCK,
        &install,
        r#"
react_native_bundle(
    name = "Bundle",
    srcs = ["apps/mobile/index.js", "apps/mobile/metro.config.js"],
    deps = ["./Dependencies"],
    entry = "apps/mobile/index.js",
    metro_config = "apps/mobile/metro.config.js",
    platform = "android",
    hermes = False,
    node = {node},
)

react_native_metro(
    name = "Metro",
    srcs = ["apps/mobile/index.js", "apps/mobile/metro.config.js"],
    deps = ["./Dependencies"],
    metro_config = "apps/mobile/metro.config.js",
    node = {node},
)
"#,
    );
    let root = workspace.root.path();
    std::fs::create_dir_all(root.join("apps/mobile")).unwrap();
    std::fs::create_dir_all(root.join("packages/local")).unwrap();
    std::fs::rename(root.join("index.js"), root.join("apps/mobile/index.js")).unwrap();
    std::fs::write(
        root.join("apps/mobile/metro.config.js"),
        "module.exports = {watchFolders:['user-watch-folder']};",
    )
    .unwrap();
    std::fs::write(
        root.join("packages/local/package.json"),
        r#"{"name":"local","version":"1.0.0","main":"index.js"}"#,
    )
    .unwrap();
    std::fs::write(root.join("packages/local/index.js"), "module.exports = 42;").unwrap();
    let mut app: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("package.json")).unwrap()).unwrap();
    app["dependencies"]["local"] = "workspace:*".into();
    std::fs::write(root.join("apps/mobile/package.json"), app.to_string()).unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"workspace","packageManager":"pnpm@10.0.0"}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages: ['apps/*', 'packages/*']\n",
    )
    .unwrap();
    let lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("package-lock.json")).unwrap()).unwrap();
    let mut dependencies = serde_json::Map::new();
    let mut packages = serde_json::Map::new();
    let mut snapshots = serde_json::Map::new();
    for (name, version) in app["dependencies"].as_object().unwrap() {
        dependencies.insert(name.clone(), serde_json::json!({"specifier":version,"version":if name == "local" { "link:../../packages/local" } else { version.as_str().unwrap() }}));
        if name == "local" {
            continue;
        }
        let key = format!("{name}@{}", version.as_str().unwrap());
        let package = &lock["packages"][format!("node_modules/{name}")];
        packages.insert(key.clone(), serde_json::json!({"resolution":{"tarball":package["resolved"],"integrity":package["integrity"]}}));
        snapshots.insert(key, serde_json::json!({"dependencies":package.get("dependencies").cloned().unwrap_or(serde_json::json!({}))}));
    }
    std::fs::write(root.join("pnpm-lock.yaml"), serde_json::json!({"lockfileVersion":"9.0","importers":{".":{},"apps/mobile":{"dependencies":dependencies},"packages/local":{}},"packages":packages,"snapshots":snapshots}).to_string()).unwrap();
    std::fs::remove_file(root.join("package-lock.json")).unwrap();
    let manifest = root.join("struo.star");
    let targets = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, targets.replace("name = \"Dependencies\",", "name = \"Dependencies\",\n    srcs = ['**/package.json', 'packages/local/index.js'],").replace("resolver_inputs = [\"package.json\", \"package-lock.json\"]", "member = 'apps/mobile',\n    resolver_inputs = ['package.json', 'pnpm-lock.yaml', 'pnpm-workspace.yaml']")).unwrap();
    workspace.struo(&["build", "Bundle"]);
    workspace.struo(&["run", "Metro"]);
}

// Through React Native 0.82, `hermesc` ships inside `react-native/sdks/hermesc`
// and the lockfile has no `hermes-compiler` with a binary: 0.81 has none, and
// 0.82 depends on an empty `hermes-compiler@0.0.0` placeholder.
#[test]
fn bundle_compiles_hermes_with_the_compiler_bundled_in_react_native() {
    let hermesc = r"#!/usr/bin/env node
const fs = require('fs');
const args = process.argv.slice(2);
const out = args[args.indexOf('-out') + 1];
fs.writeFileSync(out, 'bytecode:' + fs.readFileSync(args[args.indexOf('-out') + 2], 'utf8'));
fs.writeFileSync(out + '.map', '{}');
";
    for (version, placeholder) in [("0.81.5", false), ("0.82.1", true)] {
        let lock = format!(
            r#"{{"lockfileVersion":3,"packages":{{"node_modules/react-native":{{"version":"{version}"}}{}}}}}"#,
            if placeholder {
                r#","node_modules/hermes-compiler":{"version":"0.0.0"}"#
            } else {
                ""
            }
        );
        let install = INSTALL.replace("0.86.0", version)
            + &format!(
                "for (const os of ['osx-bin', 'linux64-bin']) {{ write('node_modules/react-native/sdks/hermesc/' + os + '/hermesc', {hermesc:?}); fs.chmodSync('node_modules/react-native/sdks/hermesc/' + os + '/hermesc', 0o755); }}\n\
write('node_modules/react-native/scripts/compose-source-maps.js', \"require('fs').writeFileSync(process.argv[process.argv.indexOf('-o') + 1], '{{}}')\");\n{}",
                if placeholder {
                    "write('node_modules/hermes-compiler/package.json', JSON.stringify({name: 'hermes-compiler', version: '0.0.0'}));\n"
                } else {
                    ""
                }
            );
        let workspace = Workspace::with_install(
            &lock,
            &install,
            r#"
react_native_bundle(
    name = "Bundle",
    srcs = ["index.js"],
    deps = ["./Dependencies"],
    platform = "ios",
    node = {node},
)
"#,
        );
        workspace.struo(&["build", "Bundle"]);
        let bundle = std::fs::read_to_string(
            workspace
                .root
                .path()
                .join(".struo/out/Bundle/bundle/main.jsbundle"),
        )
        .unwrap();
        assert!(bundle.starts_with("bytecode:{"), "{version}: {bundle}");
    }
}
