import json
import os
from pathlib import Path
import shutil
import subprocess

repo = Path('/workspace/amp/repo')
state = Path('/tmp/forge-regression')
root = state / 'mixed'
out = repo / 'benchmarks/head-start/helix/runs/2026-12-15-942e3c4b-forge-incremental'
root.mkdir()
files = {
    'Cargo.toml': '''[package]
name = "mixed"
version = "0.1.0"
edition = "2021"
[workspace]
members = ["shared", "macros"]
[dependencies]
shared = { path = "shared" }
macros = { path = "macros" }
[build-dependencies]
shared = { path = "shared" }
''',
    'shared/Cargo.toml': '[package]\nname="shared"\nversion="0.1.0"\nedition="2021"\n',
    'shared/src/lib.rs': 'pub fn two() -> u32 { 2 }\n',
    'macros/Cargo.toml': '[package]\nname="macros"\nversion="0.1.0"\nedition="2021"\n[lib]\nproc-macro=true\n[dependencies]\nshared={path="../shared"}\n',
    'macros/src/lib.rs': 'extern crate proc_macro;\n#[proc_macro]\npub fn forty(_: proc_macro::TokenStream) -> proc_macro::TokenStream { (shared::two() * 20).to_string().parse().unwrap() }\n',
    'src/retained.rs': 'pub fn value() -> u32 { 0 }\n',
    'src/main.rs': '''mod retained;
#[cfg(validation_extra)] const EXTRA: u32 = 11;
#[cfg(not(validation_extra))] const EXTRA: u32 = 0;
fn main() { println!("sum={}:build={}", macros::forty!() + shared::two() + retained::value() + EXTRA, env!("BUILD_SHARED")); }
''',
    'build.rs': 'fn main() { println!("cargo:rustc-env=BUILD_SHARED={}", shared::two()); println!("cargo:rerun-if-changed=build.rs"); }\n',
    'struo.toml': '''[local_execution_state]
enabled = true
max_size = "128MiB"
[[target]]
name = "cargo"
kind = "cargo_workspace"
srcs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml", "build.rs", "src/**", "shared/**", "macros/**"]
[target.attrs]
codegen_backend = { select = { forge = "forge", default = "llvm" } }
''',
}
for path, source in files.items():
    destination = root / path
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(source)
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_')) or key in ('CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP'):
        del env[key]
env.update(FORGE_HOME=str(state / 'home'), STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1', STRUO_CHANGE_TRACKER='1',
           XDG_CACHE_HOME=str(state / 'mixed-cache'), XDG_CONFIG_HOME=str(state / 'config'), XDG_STATE_HOME=str(state / 'mixed-logs'))
subprocess.run(['cargo', 'generate-lockfile', '--offline'], cwd=root, env=env, check=True)
shutil.make_archive(str(out / 'correctness-fixture'), 'gztar', root)
checks = []

def build(label, expected, backend='forge'):
    command = [str(state / 'struo-patched'), '--cpu-limit', '8', '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_mixed_bin_mixed']
    if backend == 'forge':
        command.extend(['--config', 'token=forge'])
    p = subprocess.run(command, cwd=root, env=env, capture_output=True, text=True)
    (out / f'correctness-{label}.stdout').write_text(p.stdout)
    (out / f'correctness-{label}.stderr').write_text(p.stderr)
    assert p.returncode == 0, (label, p.stderr)
    result = json.loads(p.stdout)
    actual = subprocess.check_output([str(root / result['outputs'][0])], cwd=root, env=env, text=True)
    check = {'case': label, 'backend': backend, 'command': command, 'exit': p.returncode, 'cache': result['cache'], 'expected': expected, 'actual': actual, 'passed': expected == actual}
    checks.append(check)
    (out / 'correctness.json').write_text(json.dumps(checks, indent=2))
    print(json.dumps(check), flush=True)
    assert check['passed'], check

build('initial', 'sum=42:build=2\n')
(root / 'shared/src/lib.rs').write_text('pub fn two() -> u32 { 3 }\n')
build('dependency-edit', 'sum=63:build=3\n')
(root / 'shared/src/lib.rs').write_text(files['shared/src/lib.rs'])
build('dependency-revert', 'sum=42:build=2\n')
(root / '.cargo').mkdir()
(root / '.cargo/config.toml').write_text('[target."cfg(all())"]\nrustflags = ["--cfg", "validation_extra"]\n')
build('compiler-option', 'sum=53:build=2\n')
(root / 'src/retained.rs').unlink()
(root / 'src/main.rs').write_text(files['src/main.rs'].replace('mod retained;\n', '').replace('retained::value()', '7'))
build('removed-source', 'sum=60:build=2\n')
build('switch-llvm', 'sum=60:build=2\n', backend='llvm')
build('switch-forge', 'sum=60:build=2\n')
shutil.rmtree(root / '.struo')
cache = state / 'mixed-cache/struo/cas'
if cache.exists():
    shutil.rmtree(cache)
build('clean-control', 'sum=60:build=2\n')
shutil.copy(__file__, out / 'correctness.py')
