import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import crypto from 'node:crypto';
import { spawn, execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const write = (file, value) => fs.writeFileSync(file, JSON.stringify(value, null, 2) + '\n');
export async function sha256(file) {
  const hash = crypto.createHash('sha256');
  for await (const chunk of fs.createReadStream(file)) hash.update(chunk);
  return hash.digest('hex');
}
export function stats(values) {
  if (!values.length || values.some(x => !Number.isFinite(x) || x <= 0)) throw new Error('Expected positive finite observations');
  const sorted = [...values].sort((a, b) => a - b);
  const n = sorted.length;
  return { n, median: n % 2 ? sorted[n >> 1] : (sorted[n / 2 - 1] + sorted[n / 2]) / 2,
    p95: n >= 20 ? sorted[Math.ceil(n * 0.95) - 1] : null,
    min: sorted[0], max: sorted[n - 1],
    interpretation: n >= 20 ? 'descriptive only; exploratory nearest-rank build p95, not a parity test' : 'smoke run: insufficient for p95 or parity' };
}
export function summarize(samples, expectedRuns, variants) {
  if (!Number.isInteger(expectedRuns) || expectedRuns < 1) throw new Error('Invalid run count');
  if (!variants.includes('native') || !variants.includes('patched')) throw new Error('Missing required tools');
  const seen = new Set();
  for (const s of samples) {
    if (s.exit_code !== 0 || s.signal || !Number.isFinite(s.seconds) || s.seconds <= 0) throw new Error('Failed or invalid measurement; raw evidence retained');
    const key = `${s.scenario}/${s.tool}/${s.round}`;
    if (seen.has(key)) throw new Error(`Duplicate sample: ${key}`);
    seen.add(key);
    if (!variants.includes(s.tool)) throw new Error(`Unknown tool: ${s.tool}`);
    if (s.scenario !== 'seed' && (!Number.isInteger(s.round) || s.round < 1 || s.round > expectedRuns)) throw new Error('Unexpected round');
  }
  const cells = [];
  for (const scenario of new Set(samples.filter(s => s.scenario !== 'seed').map(s => s.scenario))) {
    const cell = { scenario, tools: {}, paired_ratios: {} };
    for (const tool of variants) {
      const group = samples.filter(s => s.scenario === scenario && s.tool === tool);
      if (group.length !== expectedRuns) throw new Error(`Incomplete cell: ${scenario}/${tool}`);
      cell.tools[tool] = stats(group.map(s => s.seconds));
      const rss = group.map(s => s.peak_rss_bytes).filter(Number.isFinite);
      if (rss.length === group.length) cell.tools[tool].peak_rss_bytes = stats(rss);
      if (tool !== 'native') {
        const pairs = group.map(s => {
          const native = samples.find(n => n.scenario === scenario && n.tool === 'native' && n.round === s.round);
          if (!native) throw new Error('Missing native pair');
          return { round: s.round, ratio: s.seconds / native.seconds };
        });
        cell.paired_ratios[`${tool}/native`] = { ...stats(pairs.map(p => p.ratio)), pairs,
          uncertainty: 'No inferential interval: rounds share host and seed history. Range is descriptive, not a confidence interval. No equivalence/parity claim.' };
      }
    }
    cells.push(cell);
  }
  if (!cells.length) throw new Error('No measurements');
  return cells;
}
// BSD time -l prints bytes; GNU time -v prints kibibytes. Either covers the
// waited process tree only, not daemons the build detaches.
export function peakRss(stderr) {
  const bsd = stderr.match(/^\s*(\d+)\s+maximum resident set size\s*$/m);
  if (bsd) return Number(bsd[1]);
  const gnu = stderr.match(/Maximum resident set size \(kbytes\): (\d+)/);
  return gnu ? Number(gnu[1]) * 1024 : null;
}
async function measure(args) {
  const [results, cwd, tool, scenario, round, command, ...argv] = args;
  const label = `${scenario}--${tool}--${round}`;
  const out = fs.openSync(path.join(results, 'raw', label, 'stdout'), 'wx');
  const err = fs.openSync(path.join(results, 'raw', label, 'stderr'), 'wx');
  const start = process.hrtime.bigint();
  const started = new Date().toISOString();
  let failure;
  const rss = process.env.WARM_EDIT_PEAK_RSS === '1';
  const [file, fileArgs] = rss ? ['/usr/bin/time', [os.platform() === 'darwin' ? '-l' : '-v', command, ...argv]] : [command, argv];
  const child = spawn(file, fileArgs, { cwd, stdio: ['ignore', out, err] });
  child.on('error', e => { failure = e.message; });
  const result = await new Promise(resolve => child.on('close', (code, signal) => resolve({ code, signal })));
  const seconds = Number(process.hrtime.bigint() - start) / 1e9;
  fs.closeSync(out);
  fs.closeSync(err);
  const sample = { tool, scenario, round: Number(round), started, seconds, exit_code: result.code, signal: result.signal, error: failure ?? null };
  if (rss) sample.peak_rss_bytes = peakRss(fs.readFileSync(path.join(results, 'raw', label, 'stderr'), 'utf8'));
  write(path.join(results, 'raw', label, 'time.json'), sample);
  fs.appendFileSync(path.join(results, 'samples.jsonl'), JSON.stringify(sample) + '\n');
  if (failure || result.code !== 0 || result.signal) throw new Error(`Wrapper failed: ${label}; see raw logs and time.json`);
  process.stdout.write(`${label}: ${seconds.toFixed(3)} s\n`);
}
async function metadata(args) {
  const [results, bins, work, revision, target, runs, setup, nativeBuild, editFiles] = args;
  const binaries = {};
  for (const tool of fs.readdirSync(bins).sort()) {
    const file = path.join(bins, tool);
    binaries[tool] = { sha256: await sha256(file), version: execFileSync(file, ['--version'], { encoding: 'utf8' }).trim(),
      source_revision: process.env[tool === 'patched' ? 'STRUO_SOURCE_REVISION' : 'BASELINE_SOURCE_REVISION'] ?? 'unspecified',
      build_origin: process.env[tool === 'patched' ? 'STRUO_BUILD_ORIGIN' : 'BASELINE_BUILD_ORIGIN'] ?? 'unspecified' };
  }
  const files = execFileSync('git', ['ls-files', '-z'], { cwd: work }).toString().split('\0').filter(Boolean);
  const hashes = {};
  for (const file of files) {
    const full = path.join(work, file);
    hashes[file] = !fs.existsSync(full) ? null : fs.lstatSync(full).isSymbolicLink()
      ? { symlink: fs.readlinkSync(full) } : await sha256(full);
  }
  write(path.join(results, 'source-hashes.json'), hashes);
  const competitorName = path.join(results, 'competitor-name.txt');
  const competitor = fs.existsSync(competitorName) ? {
    name: fs.readFileSync(competitorName, 'utf8').trim(),
    version: fs.readFileSync(path.join(results, 'competitor-version.txt'), 'utf8').trim(),
    state: process.env.WARM_EDIT_COMPETITOR_STATE || 'checkout only' } : null;
  const evidenceHashes = {};
  for (const file of ['project.sh', 'setup.patch', 'harness-source.patch', 'warm-edit.sh', 'warm-edit-summary.mjs', 'source-hashes.json']) {
    evidenceHashes[file] = await sha256(path.join(results, file));
  }
  write(path.join(results, 'meta.json'), {
    date: new Date().toISOString(), publication: 'unpublished experiment', revision, root_target: target, runs: Number(runs), setup,
    edit_files: editFiles.split(/\s+/).filter(Boolean),
    native_build: nativeBuild, binaries, competitor, evidence_sha256: evidenceHashes, stable_working_path: work,
    machine: { hostname: os.hostname(), platform: os.platform(), release: os.release(), arch: os.arch(), cpus: os.cpus().length,
      cpu_model: os.cpus()[0]?.model, host_memory_bytes: os.totalmem() },
    native_version: fs.readFileSync(path.join(results, 'native-version.txt'), 'utf8').trim(),
    rustc: fs.readFileSync(path.join(results, 'rustc-version.txt'), 'utf8').trim(),
    config: { local_execution_state: process.env.WARM_EDIT_LOCAL_STATE === '0' ? { enabled: false } : { enabled: true, max_size: '2GiB', applies_to: 'patched only' }, shared_cache: false,
      change_tracker: false, comment_prefix: process.env.WARM_EDIT_COMMENT_PREFIX ?? '//',
      cargo_incremental: process.env.CARGO_INCREMENTAL ?? 'unset; native profile default',
      memory_limit: 'CLI default for both Struo variants; native tool default', snapshot_method: 'tar, preserving timestamps; same root inode and path; independent tool caches',
      setup_contract: 'Input is already prepared. Copy pinned tracked tree plus recorded setup.patch; do not call setup() twice.' },
    limitations: [
      'Descriptive statistics only. Twenty observations permit an exploratory build p95, not parity or equivalence.',
      'OS page caches are not flushed; snapshot I/O can warm them. Snapshot/fetch/assertion time is excluded.',
      'No network proxy profiles, shared-output restore, remote publication check, failure recovery, compatibility or disk-pressure matrix.',
      'Compiler warmth is seeded, not asserted from elapsed time. Inspect raw compiler/state telemetry; no compile count or stage timing is fabricated.',
      'Optional behavior hooks compare changed and reverted behavior only; no automatic clean-build semantic oracle.',
      'Source file hashing and binary hashing are streaming. Full disk snapshots need space beyond the 2GiB runtime state budget.'
    ]
  });
}
function report(results) {
  const meta = JSON.parse(fs.readFileSync(path.join(results, 'meta.json')));
  const samples = fs.readFileSync(path.join(results, 'samples.jsonl'), 'utf8').trim().split('\n').map(JSON.parse);
  const variants = ['native', ...Object.keys(meta.binaries), ...(meta.competitor ? ['competitor'] : [])];
  const cells = summarize(samples, meta.runs, variants);
  const fixtures = fs.readFileSync(path.join(results, 'fixtures.txt'), 'utf8').trim();
  write(path.join(results, 'summary.json'), { meta, fixtures, cells, samples });
  const fmt = x => x === null ? 'insufficient samples' : x.toFixed(3);
  const lines = ['# Paired warm-edit experiment', '',
    'Unpublished. Descriptive statistics only; no parity claim or confidence interval. Ratios are each tool over the native tool in the same round; below 1 is faster than native. Ranges are not uncertainty bounds.', '',
    meta.runs < 20 ? 'SMOKE RUN: insufficient for p95 or parity.' : 'Exploratory nearest-rank build p95, at least 20 observations per cell.', '',
    cells.some(c => c.scenario.startsWith('live-'))
      ? 'Live run: each tool keeps one checkout, its daemons and its caches for the whole run, with no snapshot or restore. Edits accumulate per tool across rounds and files, so later rounds depend on earlier ones.'
      : 'First edits restore the independent seeded snapshot. Sequence edits accumulate per tool and file across rounds; round one is the first edit. No-op retains outputs and seeded compiler state. Output-only-local scenarios, if present, are not compiler-warm or shared-cache restores.', '',
    'Missing behavior/output-only hooks are unsupported fixtures, not successful correctness checks:', '', '```', fixtures, '```', '',
    ...(meta.competitor ? [`The competitor variant is ${meta.competitor.name} (${meta.competitor.version}).`, ''] : []),
    '| Scenario | Tool | n | Median s | Build p95 s | Paired ratio median | Paired ratio min to max | Median peak RSS MiB |',
    '| --- | --- | ---: | ---: | ---: | ---: | --- | ---: |'];
  for (const cell of cells) for (const [tool, st] of Object.entries(cell.tools)) {
    const ratio = cell.paired_ratios[`${tool}/native`];
    const rss = st.peak_rss_bytes ? (st.peak_rss_bytes.median / 2 ** 20).toFixed(0) : '-';
    lines.push(`| ${cell.scenario} | ${tool} | ${st.n} | ${fmt(st.median)} | ${fmt(st.p95)} | ${ratio ? fmt(ratio.median) : '-'} | ${ratio ? `${fmt(ratio.min)} to ${fmt(ratio.max)}` : '-'} | ${rss} |`);
  }
  lines.push('', '## Controls and unsupported conditions', '', ...meta.limitations.map(x => `- ${x}`), '',
    'See summary.json for samples, per-round paired ratios and provenance; source-hashes.json and setup.patch identify the prepared sources. Raw stdout/stderr, session logs, edit patches and monotonic time.json files are retained without removing failed evidence.', '');
  fs.writeFileSync(path.join(results, 'RESULTS.md'), lines.join('\n'));
}
if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [mode, ...args] = process.argv.slice(2);
  try {
    if (mode === 'measure') await measure(args);
    else if (mode === 'meta') await metadata(args);
    else if (mode === 'summarize') report(args[0]);
    else throw new Error('Expected measure, meta, or summarize');
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  }
}
