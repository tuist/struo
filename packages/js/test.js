"use strict";

const assert = require("node:assert/strict");
const os = require("node:os");
const fs = require("node:fs");
const childProcess = require("node:child_process");
const { ActionKey, BuildError, Cache, Compute, Graph, StruoError, digest } = require("./lib");

async function assertRejectsOnceError(work) {
  await assert.rejects(work, StruoError);
}

async function assertRejectsTypeError(work, pattern) {
  await assert.rejects(work, (error) => {
    assert(error instanceof TypeError);
    assert.match(error.message, pattern);
    return true;
  });
}

async function main() {
  const tmp = fs.mkdtempSync(`${os.tmpdir()}/struo-js-`);
  process.env.XDG_CACHE_HOME = tmp;

  const cache = new Cache();
  const blobDigest = await cache.putBlob("hello");

  assert.equal(digest("hello"), blobDigest);
  assert.equal(digest(""), await cache.putBlob(""));
  assert.equal(digest("é"), digest(Buffer.from("é", "utf8")));
  assert.throws(() => digest({}), /Cache#digest bytes/);
  await assertRejectsTypeError(() => cache.putBlob({}), /Cache#putBlob bytes/);
  assert.equal(await cache.hasBlob(blobDigest), true);
  assert.deepEqual(await cache.getBlob(blobDigest), Buffer.from("hello"));
  assert.deepEqual(await cache.getBlob(digest("")), Buffer.alloc(0));

  const explicitRoot = `${tmp}/explicit-cache`;
  const fileCache = new Cache({ localCacheRoot: explicitRoot });
  const inputPath = `${tmp}/input.bin`;
  const outputPath = `${tmp}/nested/output.bin`;
  fs.writeFileSync(inputPath, "file payload");
  const fileDigest = await fileCache.putFile(inputPath);
  assert.equal(await fileCache.getBlobToFile(fileDigest, outputPath), 12);
  assert.deepEqual(fs.readFileSync(outputPath), Buffer.from("file payload"));
  assert.equal(await cache.hasBlob(fileDigest), false);
  assert.throws(
    () => new Cache({ localCacheRoot: explicitRoot, workspaceRoot: tmp }),
    /cannot be used together/,
  );

  const actionKey = new ActionKey("compile")
    .addBytes("tool", "swiftc")
    .addDigest("source", digest("source"));
  assert.equal(actionKey.digest(), actionKey.digest());
  assert.notEqual(
    actionKey.digest(),
    new ActionKey("link")
      .addBytes("tool", "swiftc")
      .addDigest("source", digest("source"))
      .digest(),
  );
  await assertRejectsOnceError(() => cache.getBlob("not-a-digest"));
  await assertRejectsOnceError(() => cache.hasBlob("not-a-digest"));

  await assert.rejects(() => cache.getBlob(digest("absent")), { name: "StruoError", kind: "notFound" });
  await assert.rejects(() => cache.getBlob("not-a-digest"), { kind: "invalidDigest" });

  const actionDigest = digest("action");
  const result = {
    exitCode: 0,
    stdout: blobDigest,
    stderr: null,
    outputs: {},
  };
  assert.equal(await cache.putActionResult(result, actionDigest), true);
  assert.deepEqual(await cache.getActionResult(actionDigest), result);
  assert.equal(await cache.forgetAction(actionDigest), true);
  assert.equal(await cache.getActionResult(actionDigest), null);
  await assertRejectsOnceError(() => cache.putActionResult(result, "not-a-digest"));
  await assertRejectsOnceError(() => cache.getActionResult("not-a-digest"));
  await assertRejectsOnceError(() => cache.forgetAction("not-a-digest"));

  const digests = await Promise.all([
    cache.putBlob("one"),
    cache.putBlob("two"),
    cache.putBlob("three"),
  ]);
  assert.deepEqual(
    await Promise.all(digests.map((item) => cache.hasBlob(item))),
    [true, true, true],
  );

  const stats = await cache.stats();
  assert.equal(typeof stats.blobCount, "number");

  const computeCache = new Cache({ localCacheRoot: `${tmp}/compute-cache` });
  const source = `${tmp}/source`;
  fs.mkdirSync(source);
  fs.writeFileSync(`${source}/input.txt`, "hello\n");
  const sourceDigest = await computeCache.putTree(source);
  const compute = new Compute({
    pool: [{ provider: "here", executor: "local" }],
    stateRoot: `${tmp}/compute-state`,
  });
  const uppercase = (cachePolicy) => ({
    argv: ["/bin/sh", "-c", "tr a-z A-Z < src/input.txt > result.txt"],
    env: { PATH: "/usr/bin:/bin" },
    inputs: { src: sourceDigest },
    outputs: ["result.txt"],
    timeoutMs: 60_000,
    cachePolicy,
  });
  const first = await compute.run(computeCache, uppercase());
  assert.equal(first.result.exitCode, 0);
  assert.equal(first.placement, "here");
  assert.equal(first.cached, false);
  const restored = `${tmp}/restored/result.txt`;
  await computeCache.getTree(first.result.outputs["result.txt"], restored);
  assert.equal(fs.readFileSync(restored, "utf8"), "HELLO\n");
  const second = await compute.run(computeCache, uppercase());
  assert.equal(second.cached, true);
  assert.equal(second.actionDigest, first.actionDigest);
  const uncached = await compute.run(computeCache, uppercase("off"));
  assert.equal(uncached.cached, false);
  await assert.rejects(
    () => compute.run(computeCache, { ...uppercase(), cpus: 1_000_000 }),
    (error) => error instanceof StruoError && /CPUs requested/.test(error.message),
  );

  const controller = new AbortController();
  const started = Date.now();
  const slow = compute.run(
    computeCache,
    { argv: ["/bin/sleep", "30"], cachePolicy: "off", timeoutMs: 60_000 },
    { signal: controller.signal },
  );
  setTimeout(() => controller.abort(new Error("stopped")), 300);
  await assert.rejects(slow, /stopped/);
  assert(Date.now() - started < 5_000, "cancelling waited for the action");

  const root = `${tmp}/graph`;
  fs.mkdirSync(root);
  fs.writeFileSync(`${root}/words.txt`, "pear\nfig\n");
  const graph = () =>
    new Graph(root)
      .target("genrule", "words", {
        srcs: ["words.txt"],
        outs: ["sorted.txt"],
        cmd: "sort $< > $@; echo $$greetingText",
        env: { greetingText: "sorted" },
      })
      .target("genrule", "count", {
        srcs: ["./words"],
        outs: ["count.txt"],
        cmd: "grep -c . $< > $@",
      });
  const events = [];
  const built = await graph().build({
    targets: ["count"],
    cache: computeCache,
    onEvent: (event) => events.push(event),
  });
  const [[countPath, countDigest]] = Object.entries(built.targets.count.outputs);
  assert.equal(fs.readFileSync(`${root}/${countPath}`, "utf8"), "2\n");
  assert.equal(await computeCache.hasBlob(countDigest), true);
  assert.equal(built.targets.count.cached, false);
  const finishedTargets = events.filter(({ type }) => type === "targetFinished");
  assert.deepEqual(finishedTargets.map(({ target }) => target), ["words", "count"]);
  assert.equal(events.find(({ type }) => type === "actionFinished").exitCode, 0);
  assert.match(
    events.map((event) => (event.type === "log" ? event.text : "")).join(""),
    /^sorted$/m,
  );
  const rebuilt = await graph().build({ cache: computeCache });
  assert.deepEqual(Object.keys(rebuilt.targets), ["words", "count"]);
  assert.equal(rebuilt.targets.count.cached, true);

  const snapshot = Graph.fromFiles({
    "struo.star": `genrule(name = "copy", srcs = select({"chosen": ["a.txt"], "default": ["b.txt"]}), outs = ["out"], cmd = "cat $< > $@")`,
    "a.txt": { digest: await computeCache.putBlob("selected") },
    "b.txt": "default",
    empty: { directory: true },
  });
  assert.throws(() => snapshot.target("genrule", "extra"), /struo.star/);
  await assert.rejects(snapshot.build({ targets: ["copy"] }), /requires a Cache/);
  const selected = await snapshot.build({ cache: computeCache, targets: ["copy"], config: { token: "chosen" } });
  await computeCache.getTree(Object.values(selected.targets.copy.outputs)[0], `${tmp}/selected`);
  assert.equal(fs.readFileSync(`${tmp}/selected`, "utf8"), "selected");

  const bytes = Buffer.from([0, 255]);
  const typed = await Graph.fromFiles({ input: bytes })
    .target("genrule", "copy", { srcs: ["input"], outs: ["out"], cmd: "cat $< > $@" })
    .build({ cache: computeCache });
  await computeCache.getTree(Object.values(typed.targets.copy.outputs)[0], `${tmp}/binary`);
  assert.deepEqual(fs.readFileSync(`${tmp}/binary`), bytes);

  await assert.rejects(
    () => graph().target("genrul", "typo").build({ cache: computeCache }),
    (error) =>
      error instanceof BuildError &&
      error.kind === "invalidGraph" &&
      error.target === "typo" &&
      error.repairs.length > 0,
  );
  await assert.rejects(
    () => new Graph(root).target("genrule", "bad", { outs: ["o"], cmd: "exit 3" }).build({ cache: computeCache }),
    { kind: "buildFailed", target: "bad" },
  );
  await assert.rejects(() => graph().build({ remote: true, cache: computeCache }), {
    kind: "misconfigured",
  });
  await assertRejectsTypeError(() => graph().build({ target: ["count"] }), /`target`.*targets/);

  const workspace = `${tmp}/workspace`;
  fs.mkdirSync(workspace);
  fs.writeFileSync(`${workspace}/struo.star`, 'use_infrastructure(execution = {"provider": "farm"})\n');
  const workspaceCache = new Cache({ workspaceRoot: workspace });
  assert.equal(await workspaceCache.putBlob("hello"), blobDigest);
  await assert.rejects(() => new Compute().run(workspaceCache, { argv: ["true"] }), {
    kind: "misconfigured",
  });

  fs.mkdirSync(`${tmp}/shared`);
  const infrastructure = {
    providers: { files: { kind: "object_store", url: `file://${tmp}/shared` }, here: { kind: "local" } },
    cache: "files",
    execution: "here",
    credentials: { FARM_TOKEN: "424242" },
  };
  const publishing = new Cache({ workspaceRoot: workspace, infrastructure });
  const sharedDigest = await publishing.putBlob("shared at run time");
  const reading = new Cache({ localCacheRoot: `${tmp}/reading`, infrastructure });
  assert.equal((await reading.getBlob(sharedDigest)).toString(), "shared at run time");
  const placed = await new Compute({ stateRoot: `${tmp}/state` }).run(publishing, { argv: ["/bin/sh", "-c", "exit 0"] });
  assert.equal(placed.placement, "here");
  assert.ok(!require("node:util").inspect(publishing).includes("424242"));
  assert.ok(!JSON.stringify(publishing).includes("424242"));
  await assert.rejects(
    () => new Cache({ infrastructure: { ...infrastructure, credentials: { FARM_TOKEN: 424242 } } }).stats(),
    (error) => error.kind === "invalidArgument" && /FARM_TOKEN/.test(error.message) && !/424242/.test(error.message),
  );
  assert.throws(() => new Cache({ infrastructure: "farm" }), TypeError);

  const sleeping = (marker) =>
    new Graph(root).target("genrule", "slow", {
      outs: ["slow.txt"],
      cmd: `echo started; sleep 2; touch ${marker}; touch $@`,
    });
  const stop = new AbortController();
  await assert.rejects(
    () =>
      sleeping(`${tmp}/aborted`).build({
        cache: computeCache,
        signal: stop.signal,
        onEvent: ({ type, text }) => {
          if (type === "log" && text.includes("started\n")) stop.abort(new Error("no longer needed"));
        },
      }),
    /no longer needed/,
  );
  await assert.rejects(
    () =>
      sleeping(`${tmp}/threw`).build({
        cache: computeCache,
        onEvent: ({ type, text }) => {
          if (type === "log" && text.includes("started\n")) throw new Error("listener failed");
        },
      }),
    /listener failed/,
  );
  await new Promise((resolve) => setTimeout(resolve, 2_500));
  assert.equal(fs.existsSync(`${tmp}/aborted`), false, "an aborted build kept running");
  assert.equal(fs.existsSync(`${tmp}/threw`), false, "a failed listener left its build running");

  const big = `${tmp}/big.bin`;
  fs.writeFileSync(big, Buffer.alloc(256 * 1024 * 1024, 7));
  let ticks = 0;
  const ticker = setInterval(() => (ticks += 1), 5);
  await computeCache.putFile(big);
  clearInterval(ticker);
  assert(ticks > 0, "storing a file blocked the event loop");

  const report = await computeCache.collectGarbage({ maxBytes: 0 });
  assert.equal(report.removed, 0, "recently used entries were collected");
  assert(report.bytesAfter > 0);

  const missingLibrary = childProcess.spawnSync(
    process.execPath,
    ["-e", "require('./lib')"],
    {
      cwd: __dirname,
      env: {
        ...process.env,
        STRUO_LIBRARY_PATH: "/missing/libstruo.dylib",
      },
      encoding: "utf8",
    },
  );
  assert.notEqual(missingLibrary.status, 0);
  assert.match(missingLibrary.stderr, /missing|cannot open|no such file/i);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
