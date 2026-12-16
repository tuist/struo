import ast
import json
import os
from pathlib import Path
import re
import subprocess

root = Path('/tmp/forge-large')
work = root / 'helix'
out = Path('/workspace/amp/repo/benchmarks/head-start/helix/runs/2026-12-14-942e3c4b-forge-dev-live')
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_STORE_S3_')) or key in ('CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP'):
        del env[key]
env.update(FORGE_HOME=str(root / 'home'), FORGE_STORE=str(root / 'store'), FORGE_MAX_MEMORY='4G',
           STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1', STRUO_CHANGE_TRACKER='1',
           XDG_CACHE_HOME=str(root / 'cache'), XDG_CONFIG_HOME=str(root / 'config'),
           XDG_STATE_HOME=str(root / 'audit-logs'), CARGO_TARGET_DIR=str(work / 'target'))
struo = '/workspace/amp/repo/target/release/struo'
commands = {
    'cargo-llvm': ['cargo', 'build', '--locked', '--offline', '-j', '8', '-p', 'helix-term', '--bin', 'hx'],
    'struo-llvm': [struo, '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx'],
    'struo-forge': [struo, '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx', '--config', 'token=forge'],
}
source = work / 'helix-term/src/main.rs'
original = source.read_text()
assert original.count('println!("helix {}", VERSION_AND_GIT_HASH);') == 1
checks = []
try:
    source.write_text(original.replace('println!("helix {}", VERSION_AND_GIT_HASH);', 'println!("helix-audit {}", VERSION_AND_GIT_HASH);'))
    for tool, command in commands.items():
        trace = root / f'{tool}.execve'
        if not trace.exists():
            with (out / f'audit-{tool}.stdout').open('w') as stdout, (out / f'audit-{tool}.stderr').open('w') as stderr:
                subprocess.run(['strace', '-f', '-e', 'trace=execve', '-s', '262144', '-o', str(trace), *command], cwd=work, env=env, stdout=stdout, stderr=stderr, check=True)
        invocations = []
        for line in trace.read_text().splitlines():
            match = re.search(r'execve\("[^\"]*rustc", (\[.*\]), ', line)
            if match:
                args = ast.literal_eval(match.group(1))
                if '--crate-name' in args and args[args.index('--crate-name') + 1] == 'hx':
                    invocations.append(args)
        assert invocations, tool
        for args in invocations:
            assert 'tokio_unstable' in args and 'target-feature=-crt-static' in args, (tool, args)
            assert any('codegen-backend=' in arg for arg in args) == (tool == 'struo-forge'), (tool, args)
        if tool.startswith('struo'):
            binary = work / json.loads((out / f'audit-{tool}.stdout').read_text())['outputs'][0]
        else:
            binary = work / 'target/debug/hx'
        version = subprocess.check_output([str(binary), '--version'], cwd=work, env=env, text=True)
        assert version == 'helix-audit 25.07.1 (1a3fdfda)\n', (tool, version)
        check = {'tool': tool, 'argv': invocations, 'native_cfg_flags_preserved': True, 'expected_backend_selected': True, 'version': version.strip()}
        checks.append(check)
        (out / 'compiler-argv-audit.json').write_text(json.dumps(checks, indent=2))
        print(json.dumps({'tool': tool, 'passed': True}), flush=True)
finally:
    source.write_text(original)
