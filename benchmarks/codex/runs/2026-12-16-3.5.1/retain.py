import hashlib
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import tarfile


root = Path.cwd()
scratch = root / '.amp/in/orb-backup'
destination = root / 'benchmarks/codex/runs/2026-12-16-3.5.1'
assert not destination.exists()
names = ('default-cli', 'default-shared', 'incremental-cli', 'incremental-shared')
sources = {name: scratch / f'codex-final-{name}' for name in names}
sources['incremental-cli'] = scratch / 'codex-final-incremental-cli-rerun'
for name in names:
    assert (sources[name] / 'completed.json').exists()
destination.mkdir()
shutil.copytree(scratch / 'codex-final-preparation', destination / 'preparation')
shutil.copytree(scratch / 'codex-final-incremental-rerun-preparation', destination / 'rerun-preparation')
for name in ('prior-scratch.sha256', 'prior-engine-binaries.sha256'):
    shutil.copy2(scratch / name, destination / 'rerun-preparation' / name)
(destination / 'rerun-preparation/compacted-directories.txt').write_text(
    (scratch / 'prior-scratch-directories.list0').read_text().replace('\0', '\n'))
shutil.copytree(scratch / 'codex-final-cold-cargo', destination / 'cold-cargo')
for name in ('release.json', 'release-source.json', 'checksums.txt', 'binary-version.txt'):
    shutil.copy2(scratch / 'codex-final-release' / name, destination / name)
shutil.copy2(scratch / 'run-final-codex-matrix.sh', destination / 'launch.sh')
shutil.copy2(scratch / 'run-final-codex-incremental-rerun.sh', destination / 'rerun.sh')
shutil.copy2(scratch / 'compact-benchmark-scratch.sh', destination / 'compact-scratch.sh')
shutil.copy2(__file__, destination / 'retain.py')
failed = destination / 'capacity-failure'
failed.mkdir()
with tarfile.open(failed / 'raw.tar.gz', 'w:gz') as archive:
    archive.add(scratch / 'codex-final-incremental-cli', arcname='codex-final-incremental-cli')
(failed / 'README.md').write_text('''# Incomplete incremental comparison: disk capacity failure

The original incremental CLI population stopped on Cargo edit 6 with exit 101. Mold reported `failed to write to an output file. Disk full?`; the linker exited with SIGBUS. This is a failed experiment, not a completed timing population or a Cargo performance result.

The archive preserves the driver, metadata, every partial sample and edit patch, process observations, stdout/stderr, available session logs and the failed launcher output. The driver restored both source files in its `finally` block. No sample from this attempt enters the completed comparison.

Before rerunning, we compressed unrelated historical diagnostics and old engine binaries, verified their contents against the originals, then removed those uncompressed copies. Both tools kept their active downloads, build outputs and compiler state. The separate `incremental-cli` population reseeded and validated both routes before timing 20 new alternating pairs. The subsequent shared-library population also has its own preparation and Cargo baseline.

Extract `raw.tar.gz` to inspect the original `codex-final-incremental-cli` directory. The completed rerun is separate; its archive prefix is `codex-final-incremental-cli-rerun`.
''')
all_rows = []
for name in names:
    source = sources[name]
    target = destination / name
    target.mkdir()
    for filename in ('meta.json', 'summary.json', 'samples.jsonl', 'validations.jsonl',
                     'maintenance.jsonl', 'source.patch', 'run.py', 'completed.json'):
        shutil.copy2(source / filename, target / filename)
    shutil.copy2(scratch / 'audit-mold-rerun.py', target / 'audit.py')
    shutil.copy2(scratch / 'summarize-mold-rerun.py', target / 'summarize.py')
    audit = subprocess.check_output(['python3', str(target / 'audit.py'), str(source)], text=True)
    (target / 'compiler-audit.json').write_text(audit)
    regenerated = subprocess.check_output(['python3', str(target / 'summarize.py'), str(target)], text=True)
    assert json.loads(regenerated) == json.loads((target / 'summary.json').read_text())
    meta = json.loads((target / 'meta.json').read_text())
    assert meta['struo_version'] == 'struo 3.5.1'
    assert meta['struo_sha256'] == '8118542c35fafc02ab071fb817fc22bd39a5e95793f3284e0bc96c8786743be9'
    assert meta['source_revision'] == '131f97104504a3f9c3f834772e4910a3f398726c'
    assert meta['cpu_affinity'] == list(range(16))
    cold_meta = json.loads((destination / 'cold-cargo/meta.json').read_text())
    assert meta['rustc_sha256'] == cold_meta['rustc_sha256']
    assert meta['cargo_sha256'] == cold_meta['cargo_sha256']
    assert meta['rustflags'] == cold_meta['environment']['RUSTFLAGS']
    assert (target / 'source.patch').read_text() == ''
    samples = [json.loads(line) for line in (target / 'samples.jsonl').read_text().splitlines()]
    maintenance = [json.loads(line) for line in (target / 'maintenance.jsonl').read_text().splitlines()]
    assert all(row['exit'] == 0 for row in maintenance)
    combined = []
    table = ['| Route | Scenario | n | Median (s) | Minimum (s) | Maximum (s) |',
             '| --- | --- | ---: | ---: | ---: | ---: |']
    for row in json.loads(regenerated):
        table.append(f"| {row['variant']} | {row['scenario']} | {row['n']} | {row['median_seconds']:.6f} | {row['min_seconds']:.6f} | {row['max_seconds']:.6f} |")
        all_rows.append(dict(experiment=name, **row))
    for variant in meta['variants']:
        if variant == 'cargo':
            continue
        rows = []
        for observation in maintenance:
            if observation['variant'] == variant:
                sample = next(s for s in samples if s['variant'] == variant and s['scenario'] == f"edit-{observation['round']}")
                rows.append(sample['elapsed_seconds'] + observation['elapsed_seconds'])
        assert len(rows) == meta['rounds']
        combined.append(dict(variant=variant, n=len(rows), median_seconds=statistics.median(rows), min_seconds=min(rows), max_seconds=max(rows)))
    (target / 'edit-plus-collection.json').write_text(json.dumps(combined, indent=2) + '\n')
    for row in combined:
        table.append(f"| {row['variant']} | edit + following collection | {row['n']} | {row['median_seconds']:.6f} | {row['min_seconds']:.6f} | {row['max_seconds']:.6f} |")
        all_rows.append(dict(experiment=name, scenario='edit-plus-collection', **row))
    with tarfile.open(target / 'raw.tar.gz', 'w:gz') as archive:
        archive.add(source, arcname=source.name)
    (target / 'README.md').write_text(f'''# Codex {name}: Struo 3.5.1 and Cargo

This population builds the root Codex CLI, with {meta['edit_scope']} source edits and {meta['rounds']} alternating pairs. It uses the published Linux Struo 3.5.1 executable. See the [comparison method and release provenance](../README.md).

## Results

{chr(10).join(table)}

The edit-plus-collection row adds each edit's following explicit Struo cache collection before taking the median. Cargo retains its native cache policy. The [compiler audit](compiler-audit.json) retains paired edit ratios, sampled compiler/linker commands and maintenance costs. A ratio below one favors Struo; overlapping samples do not establish equivalence.

## Correctness and evidence

The driver checked changed binary hashes, embedded edit markers and successful `--version` output for both routes. After the sequence, it reverted the source, removed the final CLI artifact and rebuilt each route, then checked that no edit marker remained. These checks do not run the Codex test suite or establish full behavioral equivalence.

The [metadata](meta.json), [samples](samples.jsonl), [validations](validations.jsonl), [maintenance](maintenance.jsonl) and [executed driver](run.py) describe this population. `raw.tar.gz` also contains every stdout/stderr log, edit patch, sampled process command and Struo session log, including preparation and restore controls. All observations remain in the population.

Regenerate the summary with `python3 summarize.py .`; compare it with `summary.json`. To regenerate the compiler audit, extract `raw.tar.gz` and run `python3 audit.py {source.name}`. For collection-inclusive medians, add each `maintenance.jsonl` duration to the matching variant's `edit-ROUND` sample before taking the median. Check retained files with `sha256sum --check checksums.sha256`.
''')
    checks = []
    for path in sorted(target.iterdir()):
        if path.is_file():
            with path.open('rb') as handle:
                digest = hashlib.file_digest(handle, 'sha256').hexdigest()
            checks.append(f'{digest}  {path.name}')
    (target / 'checksums.sha256').write_text('\n'.join(checks) + '\n')
    subprocess.run(['sha256sum', '--check', 'checksums.sha256'], cwd=target, check=True)
(destination / 'combined-summary.json').write_text(json.dumps(all_rows, indent=2) + '\n')
table = ['| Population | Pairs | Cargo no-op (s) | Struo no-op (s) | Cargo edit (s) | Struo edit (s) | Struo edit + collection (s) |',
         '| --- | ---: | ---: | ---: | ---: | ---: | ---: |']
for name in names:
    rows = [r for r in all_rows if r['experiment'] == name]
    def cell(variant, scenario):
        return next(r for r in rows if r['variant'] == variant and r['scenario'] == scenario)
    variant = 'incremental' if name.startswith('incremental') else 'stateless'
    values = [cell('cargo', 'noop'), cell(variant, 'noop'), cell('cargo', 'edit'), cell(variant, 'edit'), cell(variant, 'edit-plus-collection')]
    table.append(f"| [{name}]({name}/README.md) | {values[0]['n']} | " + ' | '.join(f"{r['median_seconds']:.6f}" for r in values) + ' |')
cold = json.loads((destination / 'cold-cargo/sample.json').read_text())
seed = next(json.loads(line) for line in (destination / 'default-cli/samples.jsonl').read_text().splitlines() if json.loads(line)['variant'] == 'stateless' and json.loads(line)['scenario'] == 'seed')
assert cold['exit'] == 0 and seed['exit'] == 0
results = '\n'.join(table) + f"\n\nOne cold observation per tool: Cargo **{cold['elapsed_seconds']:.6f} s**; Struo with default compiler-state policy **{seed['elapsed_seconds']:.6f} s**."
template = (scratch / 'final-codex-method.md').read_text()
assert template.count('{{RESULTS}}') == 1
(destination / 'README.md').write_text(template.replace('{{RESULTS}}', results))
checks = []
for path in sorted(destination.rglob('*')):
    if path.is_file():
        with path.open('rb') as handle:
            digest = hashlib.file_digest(handle, 'sha256').hexdigest()
        checks.append(f'{digest}  {path.relative_to(destination)}')
(destination / 'checksums.sha256').write_text('\n'.join(checks) + '\n')
subprocess.run(['sha256sum', '--check', 'checksums.sha256'], cwd=destination, check=True)
print(destination)
