import assert from "node:assert/strict";
import { test } from "node:test";
import { browserFixture } from "./test/browser-fixture.mjs";

test("browser graphs evaluate manifests, dispatch dependencies and reuse REAPI outputs", async t => {
  const fixture = await browserFixture();
  t.after(() => fixture.close());
  const page = await fixture.browser.newPage();
  const requests = [];
  page.on("request", request => requests.push(request.url()));
  await page.goto(fixture.origin);
  await page.evaluate(() => import("/lib/browser.mjs").then(({ Graph }) => Graph.fromFiles({})));
  assert.ok(!requests.some(url => url.includes("browser_build")));
  const result = await page.evaluate(async () => {
    const { Graph } = await import("/lib/browser.mjs");
    const { Compute, createExecutor } = await import("/lib/compute.mjs");
    const decoder = new TextDecoder();
    const commands = [];
    const executor = createExecutor({ commands: {
      "/bin/bash": ({ argv, files }) => {
        commands.push(argv[2]);
        const [op, input, , output] = argv[2].split(" ");
        const lines = decoder.decode(files.get(input)).trim().split("\n");
        const words = op === "sort" ? lines.sort() : lines.filter((line, i) => line !== lines[i - 1]);
        return { files: { [output]: words.join("\n") + "\n" }, stdout: op };
      },
    } });
    const remote = new Compute({ url: location.origin, fetch: executor.fetch });
    const graph = Graph.fromFiles({
      "struo.star": `load("rules.star", "declare")
declare()
genrule(name="list",srcs=["./sort"],outs=["list.txt"],cmd="uniq $< > $@")
genrule(name="unused",srcs=["other.txt"],outs=["x"],cmd="unused")`,
      "rules.star": `def declare():
    genrule(name="sort",srcs=select({"parity":["input.txt"],"default":["other.txt"]}),outs=["sorted.txt"],cmd="sort $< > $@")`,
      "input.txt": async () => new TextEncoder().encode("pear\nfig\npear\n").buffer,
      "other.txt": () => { throw Error("read an unselected input"); },
      "empty": { directory: true },
    });
    const events = [];
    const { targets } = await graph.build({ remote, targets: ["list"], config: { token: "parity" }, onEvent: e => events.push(e) });
    const output = targets.list.outputs[".struo/out/list/list.txt"];
    const rebuilt = await Graph.fromFiles({ "input.txt": await remote.putBlob("pear\nfig\npear\n") })
      .target("genrule", "sort", { srcs: ["input.txt"], outs: ["sorted.txt"], shell: "/bin/bash", cmd: "sort $< > $@" })
      .target("genrule", "list", { srcs: ["./sort"], outs: ["list.txt"], cmd: "uniq $< > $@" })
      .build({ remote });
    const platform = await Graph.fromFiles({
      "struo.star": `filegroup(name="pick", srcs=select({"linux-x86_64":["right"],"linux":["wrong"],"default":["wrong"]}))`,
      right: "chosen", wrong: "fallback",
    }).build({ remote, targets: ["pick"], config: { arch: "amd64" } });
    return { commands, events, targets, text: decoder.decode(await remote.getBlob(output)), rebuilt, picked: Object.keys(platform.targets.pick.outputs) };
  });
  assert.deepEqual(result.picked, ["right"]);
  assert.deepEqual(result.commands, ["sort input.txt > .struo/out/sort/sorted.txt", "uniq .struo/out/sort/sorted.txt > .struo/out/list/list.txt"]);
  assert.deepEqual(Object.keys(result.targets), ["list"]);
  assert.equal(result.text, "fig\npear\n");
  assert.equal(result.targets.list.cached, false);
  assert.equal(result.rebuilt.targets.sort.cached, true);
  assert.deepEqual(result.rebuilt.targets.list, { ...result.targets.list, cached: true });
  assert.deepEqual(result.events[0], { type: "planned", count: 2 });
  assert.deepEqual(result.events.filter(e => e.type === "targetFinished").map(e => e.target), ["sort", "list"]);
  assert.deepEqual(result.events.filter(e => e.type === "log").map(e => e.text), ["sort", "uniq"]);
  assert.equal(requests.filter(url => url.endsWith("browser_build_bg.wasm")).length, 1);
});

test("inline and scoped workspaces load only referenced modules and list real files", async t => {
  const fixture = await browserFixture();
  t.after(() => fixture.close());
  const page = await fixture.browser.newPage();
  await page.goto(fixture.origin);
  const result = await page.evaluate(async () => {
    const { Graph } = await import("/lib/browser.mjs");
    const { Compute, createExecutor } = await import("/lib/compute.mjs");
    const remote = new Compute({ url: location.origin, fetch: createExecutor({ commands: {} }).fetch });
    const source = 'load("rules/list.star", "declare")\ndeclare()';
    const files = {
      "rules/list.star": 'load("../opts.star", "input")\ndef declare():\n    filegroup(name="all", srcs=[input])',
      "opts.star": () => 'input = "input.txt"',
      "unused.star": () => { throw Error("unreferenced module read"); },
      "input.txt": "ok",
    };
    const tree = { "opts.star": "fail()", "app/struo.star": source };
    for (const [name, value] of Object.entries(files)) tree[`app/${name}`] = value;
    const tooMany = { "struo.star": "" };
    for (let i = 0; i < 32; i++) { tooMany["struo.star"] += `load("m${i}.star", "x")\n`; tooMany[`m${i}.star`] = "x = 1"; }
    const tooLarge = { "struo.star": 'load("a.star", "x")\nload("b.star", "y")' };
    for (const name of ["a", "b"]) tooLarge[`${name}.star`] = "#".repeat(70000);
    const manyInputs = { "struo.star": 'filegroup(name="all", srcs=[])' };
    for (let i = 0; i < 257; i++) manyInputs[`f${i}`] = "";
    const limits = [];
    for (const files of [tooMany, tooLarge, manyInputs]) {
      limits.push(await Graph.fromFiles(files).build({ remote, targets: ["all"] }).then(() => "built", e => [e.kind, e.message]));
    }
    const rejected = [["app/opts.star", tree], ["app", null], ["../app", tree]].map(args => {
      try { Graph.fromWorkspace(...args); return "accepted"; } catch (e) { return [e.name, e.message]; }
    });
    const outputs = async graph => Object.keys((await graph.build({ remote, targets: ["all"] })).targets.all.outputs);
    return { limits, rejected, outputs: [await outputs(Graph.fromStarlark(source, files)),
      await outputs(Graph.fromWorkspace("app/struo.star", tree)),
      await outputs(Graph.fromWorkspace("./app", tree)),
      await outputs(Graph.fromFiles({ "input.txt": "ok" }).target("filegroup", "all", { srcs: ["*"] }))] };
  });
  assert.deepEqual(result.outputs, Array(4).fill(["input.txt"]));
  assert.deepEqual(result.limits, [
    ["exhausted", "Browser graphs support 32 modules"],
    ["exhausted", "Starlark modules exceed their combined limit of 131072 bytes at b.star"],
    ["exhausted", "Browser graphs support 256 input paths"],
  ]);
  assert.deepEqual(result.rejected, [
    ["BuildError", "a workspace file must be named struo.star"],
    ["TypeError", "files must be an object mapping paths to files"],
    ["BuildError", "Invalid snapshot path: ../app"],
  ]);
});

test("graph errors, cancellation, and memory admission stop downstream work", async t => {
  const fixture = await browserFixture();
  t.after(() => fixture.close());
  const page = await fixture.browser.newPage();
  await page.goto(fixture.origin);
  const result = await page.evaluate(async () => {
    const { Graph, BuildError } = await import("/lib/browser.mjs");
    const { Compute, createExecutor } = await import("/lib/compute.mjs");
    const controller = new AbortController();
    const executor = createExecutor({ commands: { "/bin/bash": ({ argv, signal }) => {
      if (argv[2] !== "wait") return { exitCode: 9 };
      queueMicrotask(() => controller.abort(new Error("stop")));
      return new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason)));
    } } });
    const remote = new Compute({ url: location.origin, fetch: executor.fetch });
    async function failure(graph, options) {
      try { await graph.build({ remote, ...options }); }
      catch (e) { return [e instanceof BuildError, e.kind, e.target, e.code, e.message]; }
    }
    const graph = Graph.fromFiles({ "a": { base64: "YQ==" }, "b": new Uint8Array([98]) });
    for (const name of ["a", "b"]) graph.target("genrule", name, { srcs: [name], cmd: "fail", outs: ["out"] });
    const waiting = Graph.fromFiles({}).target("genrule", "wait", { cmd: "wait", outs: ["out"] });
    const cancelled = await failure(waiting, { signal: controller.signal });
    const reader = new AbortController();
    const stalled = await failure(Graph.fromFiles({ "struo.star": () => {
      queueMicrotask(() => reader.abort(new Error("stop reading")));
      return new Promise(() => {});
    } }), { signal: reader.signal });
    const unknown = await failure(graph, { targets: ["missing"] });
    const invalid = await failure(Graph.fromFiles({}).target("genrule", "bad", { outs: ["out"] }));
    const failed = await failure(graph, { memoryLimit: 1024 * 1024 });
    return { cancelled, stalled, unknown, invalid, failed, executions: executor.stats.executions };
  });
  assert.equal(result.stalled[4], "stop reading");
  assert.equal(result.cancelled[4], "stop");
  assert.deepEqual(result.unknown.slice(0, 4), [true, "invalidGraph", "missing", "unknown_target"]);
  assert.deepEqual(result.invalid.slice(0, 4), [true, "invalidGraph", "bad", "genrule_missing_command"]);
  assert.deepEqual(result.failed.slice(0, 3), [true, "buildFailed", "a"]);
  assert.equal(result.executions, 2);
});
