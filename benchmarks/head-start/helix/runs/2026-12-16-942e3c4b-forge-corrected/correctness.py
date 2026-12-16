import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile


repo = Path('/workspace/amp/repo')
state = Path('/tmp/forge-corrected')
out = Path(__file__).resolve().parent
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_STORE_S3_')) or key in ('CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP'):
        del env[key]
env.update(FORGE_HOME=str(state / 'home'), STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1',
           STRUO_CHANGE_TRACKER='1', XDG_CACHE_HOME=str(state / 'checks-cache'),
           XDG_CONFIG_HOME=str(state / 'config'), XDG_STATE_HOME=str(state / 'checks-logs'))
checks = []

for backend in ('llvm', 'forge'):
    root = state / ('checks-confirmed-' + backend)
    root.mkdir()
    with tarfile.open(out / 'correctness-fixture.tar.gz') as archive:
        archive.extractall(root, filter='data')
    manifest = root / 'struo.toml'
    manifest.write_text(manifest.read_text().replace('[target.attrs]\n', '[target.attrs]\nresolver_inputs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml", ".cargo/config", ".cargo/config.toml", "rust-toolchain", "rust-toolchain.toml"]\n'))
    main = root / 'src/main.rs'
    original_main = main.read_text()

    def build(label, expected, target='cargo_mixed_bin_mixed', succeeds=True):
        command = [str(repo / 'target/release/struo'), '--cpu-limit', '8', '--memory-limit', '4GiB', '--format=json', 'build', target]
        if backend == 'forge':
            command.extend(['--config', 'token=forge'])
        before = set((state / 'checks-logs').rglob('*.log'))
        p = subprocess.run(command, cwd=root, env=env, capture_output=True, text=True)
        folder = out / 'correctness' / (backend + '-' + label)
        folder.mkdir(parents=True)
        (folder / 'stdout').write_text(p.stdout)
        (folder / 'stderr').write_text(p.stderr)
        for log in set((state / 'checks-logs').rglob('*.log')) - before:
            shutil.copy(log, folder / log.name)
        actual = None
        if succeeds:
            assert p.returncode == 0, (backend, label, p.stderr)
            result = json.loads(p.stdout)
            actual = subprocess.check_output([str(root / result['outputs'][0])], cwd=root, env=env, text=True)
            assert actual == expected, (backend, label, expected, actual)
        else:
            assert p.returncode != 0, (backend, label, p.stdout)
            error = json.loads(p.stderr.splitlines()[-1])['error']['message']
            assert error.startswith('no target matches `' + target + '`'), (backend, label, error)
        checks.append({'backend': backend, 'case': label, 'command': command, 'exit': p.returncode,
                       'expected': expected, 'actual': actual, 'expected_failure': not succeeds, 'passed': True})
        (out / 'correctness.json').write_text(json.dumps(checks, indent=2))
        print(backend, label, 'passed', flush=True)

    build('initial', 'sum=42:build=2\n')
    (root / 'shared/src/lib.rs').write_text('pub fn two() -> u32 { 3 }\n')
    build('dependency-edit', 'sum=63:build=3\n')
    (root / 'shared/src/lib.rs').write_text('pub fn two() -> u32 { 2 }\n')
    build('dependency-revert', 'sum=42:build=2\n')
    script = root / 'build.rs'
    script.write_text(script.read_text().replace('shared::two()', 'shared::two() + 5'))
    build('build-script-edit', 'sum=42:build=7\n')
    (root / '.cargo').mkdir()
    (root / '.cargo/config.toml').write_text('[target."cfg(all())"]\nrustflags = ["--cfg", "validation_extra"]\n')
    build('compiler-option', 'sum=53:build=7\n')
    (root / 'src/retained.rs').unlink()
    main.write_text(original_main.replace('mod retained;\n', '').replace('retained::value()', '7'))
    build('removed-source', 'sum=60:build=7\n')
    (root / 'src/added.rs').write_text('pub fn value() -> u32 { 13 }\n')
    main.write_text(original_main.replace('mod retained;', 'mod added;').replace('retained::value()', 'added::value()'))
    build('added-source', 'sum=66:build=7\n')
    (root / 'src/bin').mkdir()
    added_bin = root / 'src/bin/added.rs'
    added_bin.write_text('fn main() { println!("added-bin"); }\n')
    build('added-target', 'added-bin\n', target='cargo_mixed_bin_added')
    added_bin.unlink()
    build('removed-target', None, target='cargo_mixed_bin_added', succeeds=False)
    shutil.rmtree(root / '.struo')
    shutil.rmtree(state / 'checks-cache/struo/cas')
    build('clean-control', 'sum=66:build=7\n')
