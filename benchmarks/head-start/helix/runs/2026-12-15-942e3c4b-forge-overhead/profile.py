import json
import os
from pathlib import Path
import resource
import subprocess
import sys
import time

repo = Path('/workspace/amp/repo')
state = Path('/tmp/forge-overhead')
work = state / 'helix'
out = repo / 'benchmarks/head-start/helix/runs/2026-12-15-942e3c4b-forge-overhead'
attempt = sys.argv[1] if len(sys.argv) > 1 else 'initial'
diagnostic = out / ('compiler-diagnostics' if attempt == 'initial' else 'compiler-diagnostics-' + attempt)
diagnostic.mkdir()
leaf, library = work / 'helix-term/src/main.rs', work / 'helix-term/src/lib.rs'
original, original_lib = leaf.read_text(), library.read_text()
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_STORE_S3_')) or key in ('CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP'):
        del env[key]
env.update(FORGE_HOME=str(state / 'home'), STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1',
           STRUO_CHANGE_TRACKER='1', XDG_CACHE_HOME=str(state / 'cache'),
           XDG_CONFIG_HOME=str(state / 'config'), XDG_STATE_HOME=str(state / 'logs'))
allowed = {'PATH', 'LD_LIBRARY_PATH', 'CARGO_MANIFEST_DIR', 'CARGO_MANIFEST_PATH',
           'CARGO_CRATE_NAME', 'CARGO_PRIMARY_PACKAGE', 'CARGO_BIN_NAME', 'OUT_DIR',
           'RUSTC_BOOTSTRAP', 'FORGE_LTO', 'FORGE_CODEGEN_THREADS', 'CARGO_ENCODED_RUSTFLAGS',
           'BUILD_TARGET', 'VERSION_AND_GIT_HASH', 'HELIX_DISABLE_AUTO_GRAMMAR_BUILD'}
observations = []
os.sched_setaffinity(0, sorted(os.sched_getaffinity(0))[:8])

def save_command(process):
    args = (process / 'cmdline').read_bytes().decode().rstrip('\0').split('\0')
    if not args or not args[0].endswith('/rustc') or '--crate-name' not in args:
        return None
    name = args[args.index('--crate-name') + 1]
    if name not in ('hx', 'helix_term'):
        return None
    cwd = os.readlink(process / 'cwd')
    if cwd != str(work):
        return None
    entries = (process / 'environ').read_bytes().decode().rstrip('\0').split('\0')
    actual_env = dict(item.split('=', 1) for item in entries if '=' in item)
    selected = {k: v for k, v in actual_env.items() if k in allowed or k.startswith('CARGO_PKG_')}
    return name, {'argv': args, 'cwd': cwd, 'env': selected,
                  'omitted_environment_keys': sorted(set(actual_env) - set(selected))}

try:
    for backend in (sys.argv[2:] or ('llvm', 'forge')):
        leaf.write_text(original.replace('println!("helix {}", VERSION_AND_GIT_HASH);', f'println!("helix-capture-{attempt} {{}}", VERSION_AND_GIT_HASH);'))
        library.write_text(original_lib + '\n' * (1 if attempt == 'initial' else 2))
        command = [str(repo / 'target/release/struo'), '--cpu-limit', '8', '--memory-limit', '4GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx']
        if backend == 'forge':
            command.extend(['--config', 'token=forge'])
        captured = {}
        samples = []
        with (diagnostic / f'{backend}-capture.stdout').open('w') as stdout, (diagnostic / f'{backend}-capture.stderr').open('w') as stderr:
            process = subprocess.Popen(command, cwd=work, env=env, stdout=stdout, stderr=stderr)
            capture_start = time.perf_counter()
            while process.poll() is None:
                root_running = False
                for proc in Path('/proc').iterdir():
                    if not proc.name.isdecimal():
                        continue
                    try:
                        found = save_command(proc)
                        if found:
                            captured[found[0]] = found[1]
                            root_running |= found[0] == 'hx'
                    except (OSError, UnicodeError):
                        pass
                try:
                    parent = Path('/proc') / str(process.pid)
                    counters = dict((k, int(v)) for k, v in (line.split(':') for line in (parent / 'io').read_text().splitlines()))
                    stat = (parent / 'stat').read_text().rsplit(') ', 1)[1].split()
                    samples.append({'seconds': time.perf_counter()-capture_start, 'root_running': root_running,
                                    'parent_cpu_seconds': (int(stat[11])+int(stat[12]))/os.sysconf('SC_CLK_TCK'), **counters})
                except OSError:
                    pass
                time.sleep(0.02)
            assert process.returncode == 0, (diagnostic / f'{backend}-capture.stderr').read_text()[-2000:]
        (diagnostic / f'{backend}-parent-io.json').write_text(json.dumps(samples, indent=2))
        assert set(captured) == {'hx', 'helix_term'}, captured.keys()
        (diagnostic / f'{backend}-commands.json').write_text(json.dumps(captured, indent=2))
        result = json.loads((diagnostic / f'{backend}-capture.stdout').read_text())
        actual = subprocess.check_output([str(work / result['outputs'][0]), '--version'], cwd=work, text=True)
        assert actual == f'helix-capture-{attempt} 25.07.1 (1a3fdfda)\n', actual
        for name in ('helix_term', 'hx'):
            selected = captured[name]
            args = selected['argv'][:]
            assert not any(a.startswith('@') for a in args), 'Retain and expand response files before replaying'
            scratch = state / 'compiler-profile' / attempt / backend / name
            scratch.mkdir(parents=True)
            (scratch / 'metadata').mkdir()
            normal_output = '.struo/out/cargo_helix_term' + ('_bin_hx' if name == 'hx' else '')
            args = [a.replace(normal_output, str(scratch)) if a.startswith('--emit=') or (i and args[i-1] in ('-o', '--out-dir')) else a for i, a in enumerate(args)]
            args = [a if not a.startswith('incremental=') else 'incremental=' + str(scratch / 'incremental') for a in args]
            args.append('-Ztime-passes')
            for i, arg in enumerate(args):
                if arg == '--out-dir':
                    Path(args[i+1]).mkdir(parents=True, exist_ok=True)
                elif arg == '-o':
                    Path(args[i+1]).parent.mkdir(parents=True, exist_ok=True)
                elif arg.startswith('--emit='):
                    for emit in arg[len('--emit='):].split(','):
                        if '=' in emit:
                            Path(emit.split('=', 1)[1]).parent.mkdir(parents=True, exist_ok=True)
            replay_env = selected['env'] | {'RUSTC_BOOTSTRAP': '1'}
            if backend == 'forge':
                replay_env.update(FORGE_TIME='1', FORGE_TIMINGS_LOG=str(diagnostic / f'{backend}-{name}.tsv'))
            for step in (range(3) if name == 'hx' else range(1)):
                if name == 'hx':
                    leaf.write_text(original.replace('println!("helix {}", VERSION_AND_GIT_HASH);', f'println!("helix-profile{step} {{}}", VERSION_AND_GIT_HASH);'))
                before = resource.getrusage(resource.RUSAGE_CHILDREN)
                started = time.perf_counter()
                with (diagnostic / f'{backend}-{name}-{step}.stdout').open('w') as stdout, (diagnostic / f'{backend}-{name}-{step}.stderr').open('w') as stderr:
                    completed = subprocess.run(args, cwd=work, env=replay_env, stdout=stdout, stderr=stderr)
                elapsed = time.perf_counter() - started
                after = resource.getrusage(resource.RUSAGE_CHILDREN)
                check = {'backend': backend, 'crate': name, 'step': step, 'exit': completed.returncode,
                         'seconds': elapsed, 'user_seconds': after.ru_utime-before.ru_utime,
                         'system_seconds': after.ru_stime-before.ru_stime, 'argv': args,
                         'affinity': sorted(os.sched_getaffinity(0))}
                observations.append(check)
                (diagnostic / 'observations.json').write_text(json.dumps(observations, indent=2))
                assert completed.returncode == 0, (diagnostic / f'{backend}-{name}-{step}.stderr').read_text()[-3000:]
                if name == 'hx':
                    executable = Path(args[args.index('-o') + 1])
                    actual = subprocess.check_output([str(executable), '--version'], cwd=work, text=True)
                    expected = f'helix-profile{step} 25.07.1 (1a3fdfda)\n'
                    assert actual == expected, (actual, expected)
                    check['validated_version'] = actual.strip()
                    (diagnostic / 'observations.json').write_text(json.dumps(observations, indent=2))
                print(json.dumps({k:v for k,v in check.items() if k != 'argv'}), flush=True)
finally:
    leaf.write_text(original)
    library.write_text(original_lib)
