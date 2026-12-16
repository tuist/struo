from pathlib import Path
import hashlib
import json
import os
import shutil
import subprocess


repo = Path('/workspace/amp/repo')
state = Path('/tmp/forge-corrected')
work = state / 'helix'
out = Path(__file__).resolve().parent / 'replay-probe'
out.mkdir()
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_STORE_S3_')) or key in ('CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP'):
        del env[key]
env.update(FORGE_HOME=str(state / 'home'), STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1',
           STRUO_CHANGE_TRACKER='1', XDG_CACHE_HOME=str(state / 'cache'), XDG_CONFIG_HOME=str(state / 'config'),
           XDG_STATE_HOME=str(state / 'logs'), HELIX_RUNTIME=str(work / 'runtime'))
source = work / 'helix-term/src/main.rs'
original = source.read_text()
observations = []
try:
    for label in ('seed', 'edit'):
        if label == 'edit':
            source.write_text(original.replace('println!("helix {}", VERSION_AND_GIT_HASH);', 'println!("helix-probe {}", VERSION_AND_GIT_HASH);'))
        before = set((state / 'logs').rglob('*.log'))
        command = [str(repo / 'target/release/struo'), '--cpu-limit', '8', '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx']
        p = subprocess.run(command, cwd=work, env=env, capture_output=True, text=True)
        (out / (label + '.stdout')).write_text(p.stdout)
        (out / (label + '.stderr')).write_text(p.stderr)
        assert p.returncode == 0, p.stderr
        folder = out / label
        folder.mkdir()
        for log in set((state / 'logs').rglob('*.log')) - before:
            shutil.copy(log, folder / log.name)
        snapshot = work / '.struo/deferred-graph.partial.json'
        shutil.copy(snapshot, folder / snapshot.name)
        data = json.loads(snapshot.read_text())
        actual = subprocess.check_output([str(work / json.loads(p.stdout)['outputs'][0]), '--version'], env=env, text=True)
        expected = ('helix-probe' if label == 'edit' else 'helix') + ' 25.07.1 (1a3fdfda)\n'
        assert actual == expected, actual
        observations.append({'label': label, 'command': command, 'version': actual,
                             'source_sha256': hashlib.sha256(source.read_bytes()).hexdigest(),
                             'loading_source_sha256': data['loading']['files'].get(str(source)),
                             'producer_source_count': len(data['evidence']['sources'])})
finally:
    source.write_text(original)
(out / 'observations.json').write_text(json.dumps(observations, indent=2) + '\n')
