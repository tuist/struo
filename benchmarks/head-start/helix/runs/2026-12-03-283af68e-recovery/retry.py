#!/usr/bin/env python3
"""Repeat the final control without replacing the live watcher's directory."""
from pathlib import Path

import run as experiment

OUT = Path(__file__).resolve().parent / 'after-retry'


def main():
    OUT.mkdir()
    (OUT / 'raw').mkdir()
    experiment.OUT = OUT
    experiment.save('meta.json', dict(
        reason='Original after block hit nine-second tracker barrier timeouts after replacing .struo from a snapshot. Restart the benchmark workspace tracker before this retry; keep directories in place.',
        original_after_block_retained=True,
        method='Same pinned baseline executable, ten native/Struo pairs per main cell, new comment and semantic prefixes, excluded prime, no snapshot extraction.',
        baseline_sha256=experiment.digest(experiment.BINARIES['baseline'])))
    paths = {name: experiment.WORK / path for name, path in [
        ('leaf', 'helix-term/src/commands.rs'), ('core', 'helix-core/src/lib.rs'),
        ('semantic', 'helix-term/src/main.rs')]}
    originals = {name: path.read_bytes() for name, path in paths.items()}
    try:
        experiment.pair('baseline', 'after-prime', 1)
        for round_ in range(11, 21):
            experiment.pair('baseline', 'unchanged', round_)
        for name in ['leaf', 'core']:
            for round_ in range(11, 21):
                with paths[name].open('ab') as file:
                    file.write(f'\n// recovery-after-retry-{name}-novel-{round_:02}\n'.encode())
                experiment.pair('baseline', name, round_)
            paths[name].write_bytes(originals[name])
            experiment.pair('baseline', 'after-' + name + '-revert', 1)
        original = originals['semantic'].decode()
        before = 'println!("helix {}", VERSION_AND_GIT_HASH);'
        assert original.count(before) == 1
        for round_ in range(4, 6):
            prefix = f'helix-recovery-after-retry-{round_}'
            paths['semantic'].write_text(original.replace(before, f'println!("{prefix} {{}}", VERSION_AND_GIT_HASH);'))
            output = experiment.pair('baseline', 'semantic-change', round_)
            assert output[0].startswith((prefix + ' ').encode())
            paths['semantic'].write_bytes(originals['semantic'])
            output = experiment.pair('baseline', 'semantic-revert', round_)
            assert output[0].startswith(b'helix ')
    finally:
        for name, path in paths.items():
            path.write_bytes(originals[name])
        experiment.summarize()
    experiment.save('validation.json', dict(successful_builds=74,
        matching_output_pairs=37, semantic_changes=2, semantic_reverts=2,
        sources_restored=True))


if __name__ == '__main__':
    main()
