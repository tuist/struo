import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { performance } from 'node:perf_hooks'
import { fileURLToPath } from 'node:url'

const [before, after, output, count = '20', mode] = process.argv.slice(2)
const nativeOnly = after === '--against-native'
const cliOnly = mode === '--cli-only'
const rounds = Number(count)
assert(before && after && output && Number.isInteger(rounds) && rounds > 0 && (mode === undefined || cliOnly),
  'usage: node run.mjs BASELINE CANDIDATE|--against-native NEW_RESULTS_DIRECTORY [PAIRS] [--cli-only]')
assert.equal(process.version, 'v26.10.0')
const fixture = path.dirname(fileURLToPath(import.meta.url))
const binaries = { before: path.resolve(before), ...(nativeOnly ? {} : { after: path.resolve(after) }) }
assert(process.env.BASELINE_REVISION && (nativeOnly || process.env.CANDIDATE_REVISION), 'record Struo source revisions')
const results = path.resolve(output)
fs.mkdirSync(results)
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'struo-js-pairs-'))
const hash = file => createHash('sha256').update(fs.readFileSync(file)).digest('hex')
const runners = ['jest', 'vitest']
const modes = Object.keys(binaries)
const cliModes = [...modes, 'native']
const rows = []
const logs = fs.openSync(path.join(results, 'commands.jsonl'), 'w')
const parse = file => JSON.parse(fs.readFileSync(file, 'utf8'))
const unit = (target, file, name) => `${target}::${encodeURIComponent(JSON.stringify([file, name]))}`
const testNames = revision => [`semantic edit ${revision}`, ...Array.from({ length: 63 }, (_, i) => `stable ${i}`)]

function cmd(phase, mode, runner, round, exe, args, options) {
  const start = performance.now()
  const execution = spawnSync(exe, args, { encoding: 'utf8', ...options })
  const ms = performance.now() - start
  const row = { phase, mode, runner, round, ms, status: execution.status, stdout: execution.stdout, stderr: execution.stderr }
  fs.writeSync(logs, JSON.stringify(row) + '\n')
  assert.ifError(execution.error)
  assert.equal(execution.status, 0, execution.stdout + execution.stderr)
  return row
}

function prepare(mode) {
  const root = path.join(scratch, mode)
  fs.mkdirSync(root)
  fs.mkdirSync(path.join(root, 'tests'))
  const home = path.join(scratch, `${mode}-home`)
  fs.mkdirSync(home)
  const env = { PATH: `${path.dirname(process.execPath)}${path.delimiter}${process.env.PATH}`, HOME: home,
    XDG_CACHE_HOME: path.join(home, 'cache'), XDG_CONFIG_HOME: path.join(home, 'config'),
    XDG_DATA_HOME: path.join(home, 'data'), XDG_STATE_HOME: path.join(home, 'state'),
    STRUO_CHANGE_TRACKER: '0', STRUO_CACHE_PROVIDER: 'local', LANG: 'C.UTF-8', CI: '1' }
  for (const file of ['package.json', 'package-lock.json']) fs.copyFileSync(path.join(fixture, file), path.join(root, file))
  cmd('install', mode, null, null, 'npm', ['ci', '--ignore-scripts', '--no-audit', '--no-fund'], { cwd: root, env })
  fs.writeFileSync(path.join(root, 'struo.star'), runners.map(runner => `${runner}_test(
    name = "${runner}",
    srcs = ["tests/${runner}.test.cjs"],
    node = ${JSON.stringify(process.execPath)},
    args = ${runner === 'vitest' ? '["--globals", "--maxWorkers=1"]' : '[]'},
)
`).join('\n'))
  return { root, env }
}

function test(mode, runner, round, phase, revision) {
  const { root, env } = state[mode]
  const source = `tests/${runner}.test.cjs`
  const names = testNames(revision)
  if (phase !== 'hit') {
    fs.writeFileSync(path.join(root, source),
      `const actual = ${revision}\ntest('semantic edit ${revision}', () => expect(actual * 2).toBe(${revision * 2}))\n` +
      Array.from({ length: 63 }, (_, i) => `test('stable ${i}', () => expect(actual + ${i}).toBe(actual + ${i}))\n`).join(''))
  }
  if (mode === 'native') {
    const outputFile = path.join(scratch, 'native-results.json')
    fs.rmSync(outputFile, { force: true })
    const args = runner === 'jest'
      ? ['node_modules/jest/bin/jest.js', '--runInBand', '--json', `--outputFile=${outputFile}`, '--runTestsByPath', source]
      : ['node_modules/vitest/vitest.mjs', 'run', '--globals', '--maxWorkers=1', '--reporter=json', `--outputFile=${outputFile}`, source]
    const row = cmd(phase, mode, runner, round, process.execPath, args, { cwd: root, env })
    const report = parse(outputFile)
    assert.equal(report.success, true)
    const assertions = report.testResults.flatMap(suite => suite.assertionResults)
    assert.deepEqual(assertions.map(test => [test.fullName, test.status]), names.map(name => [name, 'passed']))
    rows.push({ phase, mode, runner, round, ms: row.ms, total: assertions.length, first: assertions[0].title })
    return
  }
  const row = cmd(phase, mode, runner, round, binaries[mode],
    ['--memory-limit', '768MiB', '--cpu-limit', '2', '--color', 'never', 'test', runner], { cwd: root, env })
  assert(row.stdout.includes(`struo: test ${runner} (${runner}_test) cache ${phase === 'hit' ? 'hit' : 'miss'}`), row.stdout)
  const outputDir = path.join(root, '.struo', 'out', runner, 'test')
  const report = parse(path.join(outputDir, 'test_results.json'))
  assert.equal(report.status, 'passed')
  assert.deepEqual(report.summary, { total: 64, passed: 64, failed: 0, skipped: 0, flaky: 0 })
  assert.deepEqual(report.cases.map(test => [test.id, test.status]), names.map(name => [unit(runner, source, name), 'passed']))
  const native = parse(path.join(outputDir, `${runner}-results.json`))
  assert.deepEqual(native.testResults.flatMap(suite => suite.assertionResults).map(test => [test.fullName, test.status]),
    names.map(name => [name, 'passed']))
  rows.push({ phase, mode, runner, round, ms: row.ms, summary: report.summary, first: report.cases[0].id })
  return path.join(outputDir, 'struo_javascript_test_adapter.mjs')
}

function compareAdapter(adapters, size) {
  const dir = path.join(scratch, `report-${size}`)
  fs.mkdirSync(dir)
  const fake = path.join(dir, 'runner.cjs')
  fs.writeFileSync(fake, `const fs = require('node:fs')
fs.copyFileSync('fixture.json', process.argv.find(arg => arg.startsWith('--outputFile=')).slice(13))\n`)
  const picked = Array.from({ length: size }, (_, i) => unit('fixture', 'selected.test.js', `case ${i}`))
  const native = { testResults: [
    { name: 'selected.test.js', assertionResults: Array.from({ length: size }, (_, i) => ({ title: `case ${i}`, fullName: `case ${i}`, status: 'passed' })) },
    { name: 'other.test.js', assertionResults: Array.from({ length: size * 2 }, (_, i) => ({ title: `case ${i}`, fullName: `case ${i}`, status: 'pending' })) },
  ] }
  fs.writeFileSync(path.join(dir, 'fixture.json'), JSON.stringify(native))
  const selected = picked.toReversed().flatMap(id => ['--struo-test-unit', id])
  const args = ['--struo-target', 'fixture', '--struo-runner-type', 'vitest', '--struo-runner-via-node', 'true',
    '--struo-runner', fake, '--struo-native-results', 'native.json', '--struo-results', 'normalized.json', ...selected]
  for (let round = 0; round < rounds; round++) {
    const digests = []
    for (const mode of round % 2 ? modes.toReversed() : modes) {
      const phase = `adapter-${size}`
      const row = cmd(phase, mode, null, round, process.execPath, [adapters[mode], ...args], { cwd: dir })
      const report = parse(path.join(dir, 'normalized.json'))
      assert.deepEqual(report.cases.map(item => item.id), picked)
      assert.equal(report.summary.passed, size)
      assert.equal(hash(path.join(dir, 'native.json')), hash(path.join(dir, 'fixture.json')))
      const sha256 = hash(path.join(dir, 'normalized.json'))
      digests.push(sha256)
      rows.push({ phase, mode, runner: null, round, ms: row.ms, sha256 })
    }
    assert.equal(...digests)
  }
}

function filtered(adapters, mode, runner, round) {
  const { root, env } = state[mode]
  const source = `tests/${runner}.test.cjs`
  const names = testNames(0).filter((_, index) => index % 3 === 0)
  const ids = names.map(name => unit(runner, source, name))
  const nativeFile = path.join(scratch, `${mode}-${runner}-filtered-native.json`)
  const resultFile = path.join(scratch, `${mode}-${runner}-filtered-normalized.json`)
  const entry = runner === 'jest' ? 'node_modules/jest/bin/jest.js' : 'node_modules/vitest/vitest.mjs'
  const row = cmd('filtered-adapter', mode, runner, round, process.execPath,
    [adapters[mode], '--struo-target', runner, '--struo-runner-type', runner, '--struo-runner-via-node', 'true',
      '--struo-runner', entry, '--struo-native-results', nativeFile, '--struo-results', resultFile,
      ...ids.toReversed().flatMap(id => ['--struo-test-unit', id]), '--',
      ...(runner === 'vitest' ? ['--globals', '--maxWorkers=1'] : [])], { cwd: root, env })
  const report = parse(resultFile)
  assert.deepEqual(report.cases.map(item => [item.id, item.status]), ids.map(id => [id, 'passed']))
  const native = parse(nativeFile)
  assert.equal(native.success, true)
  const assertions = native.testResults.flatMap(suite => suite.assertionResults)
  assert.deepEqual(assertions.filter(test => test.status === 'passed').map(test => test.fullName), names)
  assert.equal(assertions.length, 64)
  rows.push({ phase: 'filtered-adapter', mode, runner, round, ms: row.ms, verified: names.length })
}

const state = {}
try {
  const meta = { baseline: process.env.BASELINE_REVISION, candidate: process.env.CANDIDATE_REVISION,
    binaries: Object.fromEntries(modes.map(mode => [mode, hash(binaries[mode])])), node: process.version,
    npm: spawnSync('npm', ['--version'], { encoding: 'utf8' }).stdout.trim(),
    lockfileSha256: hash(path.join(fixture, 'package-lock.json')), rounds, cliOnly, platform: os.platform(),
    release: os.release(), arch: os.arch(), cpu: os.cpus()[0].model, cpus: os.availableParallelism(), memoryBytes: os.totalmem(), date: new Date().toISOString() }
  if (!nativeOnly) assert.notEqual(meta.binaries.before, meta.binaries.after)
  fs.writeFileSync(path.join(results, 'meta.json'), JSON.stringify(meta, null, 2) + '\n')
  const adapters = {}
  for (const mode of cliModes) {
    state[mode] = prepare(mode)
    for (const runner of runners) {
      const adapter = test(mode, runner, null, 'seed', 0)
      if (cliOnly && mode === 'after') assert.equal(hash(adapter), adapters[runner])
      if (cliOnly && mode === 'before') adapters[runner] = hash(adapter)
      adapters[mode] = adapter
    }
  }
  if (!cliOnly && !nativeOnly) {
    const baselineAdapter = fs.readFileSync(adapters.before, 'utf8')
    const candidateAdapter = fs.readFileSync(adapters.after, 'utf8')
    assert.notEqual(baselineAdapter, candidateAdapter)
    assert.equal(candidateAdapter, baselineAdapter.replace('  let duplicates = false',
      '  const requested = options.units.length ? new Set(options.units) : null\n  let duplicates = false')
      .replace('options.units.length && !options.units.includes(identifier)', 'requested && !requested.has(identifier)'))
    fs.writeFileSync(path.join(results, 'adapter-sha256.json'), JSON.stringify({ before: hash(adapters.before), after: hash(adapters.after) }, null, 2) + '\n')
    for (const size of [64, 4000]) compareAdapter(adapters, size)
    for (let round = 0; round < rounds; round++) {
      for (const runner of round % 2 ? runners.toReversed() : runners) {
        for (const mode of round % 2 ? modes.toReversed() : modes) filtered(adapters, mode, runner, round)
      }
    }
  }
  for (let round = 0; round < rounds; round++) {
    for (const runner of round % 2 ? runners.toReversed() : runners) {
      const offset = round % cliModes.length
      const order = [...cliModes.slice(offset), ...cliModes.slice(0, offset)]
      for (const mode of !nativeOnly && Math.floor(round / cliModes.length) % 2 ? order.toReversed() : order) {
        test(mode, runner, round, 'edit', round + 1)
        test(mode, runner, round, 'hit', round + 1)
      }
    }
  }
  const summary = {}
  for (const row of rows) {
    if (row.phase === 'seed') continue
    const group = summary[[row.runner, row.phase].filter(Boolean).join('-')] ??= {}
    ;(group[row.mode] ??= []).push(row.ms)
  }
  const median = values => (values[Math.floor((values.length - 1) / 2)] + values[Math.floor(values.length / 2)]) / 2
  for (const group of Object.values(summary)) {
    const deltas = group.before.map((value, i) => nativeOnly ? value - group.native[i] : group.after[i] - value).sort((a, b) => a - b)
    const nativeDeltas = group.after && group.native?.map((value, i) => group.after[i] - value).sort((a, b) => a - b)
    for (const mode of Object.keys(group)) {
      const sorted = group[mode].toSorted((a, b) => a - b)
      group[mode] = { count: sorted.length, medianMs: median(sorted),
        p95Ms: sorted[Math.ceil(sorted.length * 0.95) - 1], maxMs: sorted.at(-1) }
    }
    group.paired = { medianDeltaMs: median(deltas), losses: deltas.filter(delta => delta > 0).length }
    if (nativeDeltas) group.pairedAgainstNative = { medianDeltaMs: median(nativeDeltas), losses: nativeDeltas.filter(delta => delta > 0).length }
  }
  fs.writeFileSync(path.join(results, 'summary.json'), JSON.stringify(summary, null, 2) + '\n')
} finally {
  fs.writeFileSync(path.join(results, 'samples.json'), JSON.stringify(rows, null, 2) + '\n')
  fs.closeSync(logs)
  fs.rmSync(scratch, { recursive: true, force: true })
}
