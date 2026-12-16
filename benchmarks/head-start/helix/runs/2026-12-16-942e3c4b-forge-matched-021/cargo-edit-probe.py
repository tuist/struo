import json
import os
from pathlib import Path
import subprocess


run = Path(__file__).resolve().parent
metadata = json.loads((run / 'measure-metadata.json').read_text())
work = Path('/tmp/forge-matched-021/helix')
out = run / 'cargo-edit-probe'
out.mkdir()
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_', 'STRUO_', 'CCACHE_', 'SCCACHE_')) or key in (
        'CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER',
        'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP', 'RUSTUP_TOOLCHAIN', 'RUSTC', 'RUSTDOC', 'CARGO_MAKEFLAGS', 'MAKEFLAGS'):
        del env[key]
env.update(metadata['environment'])
sysbin = Path(env['RUSTC']).parent
env['PATH'] = str(sysbin) + os.pathsep + env['PATH']
env['CARGO_TARGET_DIR'] = '/tmp/forge-matched-021/cargo-release-probe-target'
assert not Path(env['CARGO_TARGET_DIR']).exists()
os.sched_setaffinity(0, set(metadata['cpu_affinity']))
leaf = work / 'helix-term/src/main.rs'
original = leaf.read_text()
needle = 'println!("helix {}", VERSION_AND_GIT_HASH);'
assert original.count(needle) == 1
command = [str(sysbin / 'cargo'), 'build', '--locked', '--offline', '-j8', '-p', 'helix-term', '--bin', 'hx', '--release', '-vv']
(out / 'command.json').write_text(json.dumps(command, indent=2) + '\n')
try:
    for scenario in ('cold', 'app-edit'):
        if scenario == 'app-edit':
            leaf.write_text(original.replace(needle, 'println!("helix-matched {}", VERSION_AND_GIT_HASH);'))
        with (out / f'{scenario}.stdout').open('w') as stdout, (out / f'{scenario}.stderr').open('w') as stderr:
            subprocess.run(command, cwd=work, env=env, stdout=stdout, stderr=stderr, check=True)
        actual = subprocess.check_output([str(Path(env['CARGO_TARGET_DIR']) / 'release/hx'), '--version'], text=True)
        expected = ('helix-matched ' if scenario == 'app-edit' else 'helix ') + '25.07.1 (1a3fdfda)\n'
        assert actual == expected
        (out / f'{scenario}.validation.json').write_text(json.dumps(dict(expected=expected, actual=actual), indent=2) + '\n')
finally:
    leaf.write_text(original)
