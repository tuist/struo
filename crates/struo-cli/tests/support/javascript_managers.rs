use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct NativeManagerGuard {
    tools: tempfile::TempDir,
}

impl NativeManagerGuard {
    pub fn new() -> Self {
        let guard = Self {
            tools: tempfile::tempdir().unwrap(),
        };
        let npm = Command::new("mise")
            .args(["which", "npm"])
            .output()
            .unwrap();
        assert!(npm.status.success());
        let npm = String::from_utf8(npm.stdout).unwrap().trim().to_owned();
        let script = format!(
            "#!/usr/bin/env node\nconst args = process.argv.slice(2);\nconst command = args[0] === '--ignore-workspace' ? args.slice(1) : args;\nif (command[0] !== 'run' && !(command.length === 1 && command[0] === '--version')) {{ {} }}\nconst result = require('node:child_process').spawnSync({}, command, {{stdio: 'inherit'}});\nprocess.exit(result.status ?? 1);\n",
            guard.rejection(),
            serde_json::to_string(&npm).unwrap(),
        );
        for manager in ["npm", "pnpm", "yarn", "bun"] {
            let path = guard.path().join(manager);
            std::fs::write(&path, &script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            let output = Command::new("node")
                .arg(path)
                .arg("install")
                .output()
                .unwrap();
            guard.assert_rejected(&output);
        }
        guard
    }

    pub fn path(&self) -> &Path {
        self.tools.path()
    }

    pub fn berry_cli(&self) -> PathBuf {
        let original =
            std::fs::read_to_string(std::env::var("JS_TEST_BERRY_YARN").unwrap()).unwrap();
        let source = if original.starts_with("#!") {
            original.split_once('\n').unwrap().1
        } else {
            &original
        };
        let path = self.path().join("berry.cjs");
        std::fs::write(
            &path,
            format!(
                "if (!['--version', 'struo-convert'].includes(process.argv[2])) {{ {} }}\n{source}",
                self.rejection(),
            ),
        )
        .unwrap();
        let output = Command::new("node")
            .arg(&path)
            .arg("install")
            .output()
            .unwrap();
        self.assert_rejected(&output);
        path
    }

    pub fn assert_unused(&self) {
        let marker = self.path().join("rejected");
        assert!(
            !marker.exists(),
            "Struo invoked a native install/solver: {}",
            std::fs::read_to_string(marker).unwrap_or_default()
        );
    }

    fn rejection(&self) -> String {
        format!(
            "require('node:fs').appendFileSync({}, JSON.stringify(process.argv) + '\\n'); process.exit(97);",
            serde_json::to_string(&self.path().join("rejected")).unwrap(),
        )
    }

    fn assert_rejected(&self, output: &std::process::Output) {
        assert_eq!(
            output.status.code(),
            Some(97),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::remove_file(self.path().join("rejected")).unwrap();
    }
}
