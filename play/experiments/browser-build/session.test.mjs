import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";

const dir = resolve(process.env.OUT_DIR);
const { default: init, schedule, evaluate, analyze: analyzeRules } = await import(pathToFileURL(`${dir}/browser_build.js`));
await init({ module_or_path: await readFile(`${dir}/browser_build_bg.wasm`) });
const analyze = targets => analyzeRules(JSON.stringify({ targets: JSON.parse(targets), platform: { os: "linux" } }));

test("hosted imports and directory matches are scoped to the current snapshot", () => {
  const source = 'load("rules/entry.star", "files")\nfiles()';
  const modules = {
    "rules/entry.star": 'load("../defs.star", "pattern")\ndef files():\n    filegroup(name="data", srcs=glob([pattern], exclude_directories=False))',
    "defs.star": 'pattern = "data/*"',
  };
  const read = paths => JSON.parse(evaluate(source, paths, JSON.stringify(modules)))[0].srcs;
  assert.deepEqual(read(["data/sub/a.txt", "data/empty/", "data/a.txt"]), ["data/a.txt", "data/empty", "data/sub"]);
  assert.deepEqual(read(["data/b.txt"]), ["data/b.txt"]);
  modules["defs.star"] = 'pattern = "data/**/*.txt"';
  assert.deepEqual(read(["data/sub/a.txt", "data/b.c"]), ["data/sub/a.txt"]);
  modules["defs.star"] = 'load("rules/entry.star", "files")';
  assert.throws(() => read([]), /load cycle/);
  delete modules["defs.star"];
  assert.throws(() => read([]), /Missing module: defs.star/);
  assert.throws(() => evaluate('load("../escape.star", "x")', []), /leaves the workspace/);
  assert.throws(() => evaluate(source, [".struo/state"]), /Invalid snapshot path/);
});

test("genrule expands a filegroup provider and rejects an ambiguous single source", () => {
  const source = `filegroup(name = "items", srcs = glob(["*.txt"]))
genrule(name = "combine", srcs = ["./items"], cmd = "sort $(locations ./items) > $@", outs = ["out"])`;
  const paths = ["a.txt", "b.txt", "ignored.md"];
  const [, result] = JSON.parse(analyze(evaluate(source, paths)));
  assert.deepEqual(result.actions[0].inputs, ["a.txt", "b.txt"]);
  assert.equal(result.actions[0].argv[2], "sort a.txt b.txt > .struo/out/combine/out");
  assert.throws(() => analyze(evaluate(source.replace("$(locations ./items)", "$<"), paths)), /needs exactly one file/);
});

test("the longest chain gets a slot before shorter branches and joins wait for both inputs", async () => {
  const graph = [["a", []], ["b", []], ["z", []], ["mid", ["z"]], ["end", ["a", "b", "mid"]]];
  const started = [], finished = new Set();
  await schedule(JSON.stringify(graph), async i => {
    started.push(i);
    for (const id of graph[i][1]) assert.ok(finished.has(id));
    await Promise.resolve();
    finished.add(graph[i][0]);
    return 0;
  });
  assert.equal(started[0], 2);
  assert.equal(finished.size, 5);
});

test("cycles fail before dispatch and failed producers never release consumers", async () => {
  const started = [];
  const run = graph => schedule(JSON.stringify(graph), i => { started.push(i); return 11; });
  await assert.rejects(run([["a", ["b"]], ["b", ["a"]], ["free", []]]), /cycle/);
  assert.deepEqual(started, []);
  await assert.rejects(run([["end", ["start"]], ["start", []]]), /start exited 11/);
  assert.deepEqual(started, [1]);
});
