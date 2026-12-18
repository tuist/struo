"""Run against the extracted memory diagnostic, not a timing run."""
import json
from pathlib import Path
from statistics import median
import sys


def records(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def measure(path):
    samples = records(path)
    groups = [sample['processes'] for sample in samples]
    assert any('rustc' in group for group in groups)
    assert any('ld.mold' in group or 'mold' in group for group in groups)
    if path.parent.name == 'incremental':
        assert all('watcher' in group for group in groups)

    def total(group, field='Pss'):
        return sum(process[field] for process in group.values())

    def driver(group):
        return sum(group.get(name, {}).get('Pss', 0) for name in ('driver', 'watcher'))

    peak = max(groups, key=total)
    return {
        'tree': total(peak),
        'driver': max(map(driver, groups)),
        'anonymous': max(total(group, 'Pss_Anon') for group in groups),
        'driver_at_peak': driver(peak),
        'rustc_at_peak': peak.get('rustc', {}).get('Pss', 0),
        'mold_at_peak': sum(peak.get(name, {}).get('Pss', 0) for name in ('ld.mold', 'mold')),
    }


root = Path(sys.argv[1])
for scope in ('cli', 'build-info'):
    for tool, route in [('struo', 'incremental'), ('cargo', 'cargo')]:
        folder = root / f'{tool}-{scope}'
        assert (folder / 'completed.json').exists()
        assert all(sample['exit'] == 0 for sample in records(folder / 'samples.jsonl'))
        checks = records(folder / 'validations.jsonl')
        assert checks[0]['sha256'] == checks[-1]['sha256']
        assert len({check['sha256'] for check in checks}) == 4
        assert all(check['marker_present'] for check in checks[1:4])
        assert not checks[-1]['any_edit_marker_present']
        rows = []
        for index in range(1, 4):
            name = f'edit-{index}'
            if tool == 'cargo':
                reference = root / f'struo-{scope}' / 'incremental' / f'{name}.patch'
                assert (folder / route / f'{name}.patch').read_bytes() == reference.read_bytes()
            rows.append(measure(folder / route / f'{name}.execs.memory.jsonl'))
        print(tool, scope, 'MiB (median, min, max)')
        for field in rows[0]:
            values = [row[field] / 1024 for row in rows]
            print(f'  {field}: {median(values):.1f}, {min(values):.1f}, {max(values):.1f}')
