import datetime
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time

repo = Path.cwd()
run = repo / 'benchmarks/codex/runs/2026-12-15-6a1c3bc8-paired-stateless'
record = next(json.loads(line) for line in (run / 'samples.jsonl').read_text().splitlines() if json.loads(line)['variant'] == 'stateless')
workspace = repo / '.struo/benchmarks/codex-warm-state/stateless/checkout/codex-rs'
folder = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(__file__).parent / 'codex-graph-profile'
folder = folder.resolve()
folder.mkdir(exist_ok=False)
if len(sys.argv) > 1:
    record['command'][0] = str(Path(sys.argv[1]).resolve())
receipts = list((workspace / '.struo/build-receipts').glob('*.json'))
assert len(receipts) == 1, receipts
receipt = receipts[0]
shutil.copy2(receipt, folder / receipt.name)
receipt.unlink()
command = ['perf', 'record', '-o', str(folder / 'graph.perf'), '-e', 'cpu-clock:u', '-F', '99', '-g', '--call-graph', 'dwarf,8192', '--', *record['command']]
started = time.perf_counter()
with (folder / 'stdout').open('w') as out, (folder / 'stderr').open('w') as err:
    process = subprocess.run(command, cwd=workspace, env=record['environment'], stdout=out, stderr=err)
result = {'utc': datetime.datetime.now(datetime.timezone.utc).isoformat(), 'command': command, 'exit': process.returncode, 'elapsed_seconds': time.perf_counter() - started, 'scope': 'Separate CPU diagnostic with an unchanged source and removed build receipt. Not a warm benchmark sample.'}
(folder / 'meta.json').write_text(json.dumps(result, indent=2) + '\n')
if not receipt.exists():
    shutil.copy2(folder / receipt.name, receipt)
print(json.dumps(result))
assert process.returncode == 0
