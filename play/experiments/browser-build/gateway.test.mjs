import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import { connect, createServer as grpcServer } from "node:http2";
import { connect as socketConnect } from "node:net";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { decode, encode, first, frame, text, unframe } from "../../../packages/js/lib/protobuf.mjs";
import { digestOf, encodeDigest } from "../../../packages/js/lib/reapi.mjs";
import { createGateway } from "./gateway.mjs";
import { actionLimit, execute, read, requestDigest } from "./gateway-policy.mjs";
import { forward } from "./native.mjs";
import { startIssuer } from "./issuer.mjs";

async function listen(t, server) {
  server.on("session", session => t.after(() => session.destroy()));
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => { server.close(); server.closeAllConnections?.(); });
  return `http://127.0.0.1:${server.address().port}`;
}

async function within(promise, ms = 2000) {
  let timer;
  try {
    return await Promise.race([promise, new Promise((_, reject) => {
      timer = setTimeout(() => reject(Error(`Did not settle within ${ms}ms`)), ms);
    })]);
  } finally {
    clearTimeout(timer);
  }
}

async function socket(t, origin) {
  const client = socketConnect(Number(new URL(origin).port), "127.0.0.1");
  t.after(() => client.destroy());
  await once(client, "connect");
  return client;
}

async function gateway(t, options) {
  const server = createServer((req, res) => handle(req, res).catch(() => res.writeHead(400).end()));
  const origin = await listen(t, server);
  const { handle, close } = await createGateway(server.address().port, options);
  t.after(close);
  return origin;
}

test("device sign-in binds approval and both gRPC services to one browser and project", async t => {
  let now = Date.now();
  t.mock.method(Date, "now", () => now);
  const token = `test.${Buffer.from(JSON.stringify({ exp: Math.floor(now / 1000) + 90 })).toString("base64url")}.test`;
  const action = encode([[6, encode([[1, 20]])]]);
  const key = encodeDigest(await digestOf(action));
  const destinations = [];
  const blocked = Promise.withResolvers();
  const upstream = await listen(t, grpcServer(async (req, res) => {
    assert.equal(req.headers.authorization, `Bearer ${token}`);
    assert.equal(req.headers["x-tuist-account-handle"], "team");
    assert.equal(req.headers.cookie, undefined);
    const message = decode(unframe(await new Response(req).bytes()).messages[0]);
    assert.equal(text(first(message, 1)), "sample");
    if (req.url === read && destinations.length === 3) return blocked.resolve();
    if (req.url === read) return res.end(frame([encode([[1, encode([[1, key], [2, action]])]])]));
    assert.equal(req.url, execute);
    res.end(frame([encode([[3, true]])]));
  }));
  let storage = "grpcs://demo.kura.tuist.dev";
  let pending = true;
  const origin = await gateway(t, { project: "team/sample", dial(address) {
    destinations.push(address);
    return connect(upstream);
  }, async fetch(url, options) {
    assert.equal(options.redirect, "error");
    if (url === "https://tuist.dev/api/auth/device_codes") return Response.json({ device_code: "private", user_code: "TEST-CODE",
      verification_uri: "https://tuist.dev/auth/device", expires_in: 300, interval: 1 });
    if (url === "https://tuist.dev/api/auth/device_code/private") {
      if (pending) { pending = false; return new Response(null, { status: 202 }); }
      return Response.json({ access_token: token, refresh_token: "unused" });
    }
    assert.equal(url, "https://tuist.dev/api/remote-execution/team/sample/capabilities");
    assert.equal(options.headers.authorization, `Bearer ${token}`);
    return Response.json({ endpoint: "grpcs://execution.tuist.dev", client_cas_endpoint: storage });
  } });
  const post = (path, cookie, headers, body) => fetch(origin + path, { method: "POST", body,
    headers: { origin, "sec-fetch-site": "same-origin", cookie, ...headers } });
  const start = async () => {
    const response = await post("/device/start", "");
    assert.deepEqual(await response.json(), { code: "TEST-CODE", url: "https://tuist.dev/auth/device", delay: 1000 });
    return response.headers.get("set-cookie").split(";")[0];
  };
  const poll = cookie => { now += 1100; return post("/device/poll", cookie); };
  const flow = await start();
  assert.equal((await poll("")).status, 410);
  assert.equal((await poll(flow)).status, 202);
  const approved = await poll(flow);
  assert.equal(approved.status, 204);
  assert.equal((await poll(flow)).status, 410);
  const cookie = approved.headers.getSetCookie()[0].split(";")[0];
  const current = async cookie => fetch(origin + "/session", { headers: { cookie } });
  const info = await (await current(cookie)).json();
  assert.deepEqual(Object.keys(info).sort(), ["csrf", "project"]);
  const headers = { "x-csrf-token": info.csrf, "x-project": "team/sample", "content-type": "application/grpc-web+proto" };
  const path = `/executor/${crypto.randomUUID()}${execute}`;
  const body = frame([encode([[6, key]])]);
  assert.equal((await post(path, "", headers, body)).status, 401);
  assert.equal((await post(path, cookie, { ...headers, "x-project": "team/other" }, body)).status, 403);
  assert.equal((await post(path, cookie, headers, frame([encode([[1, "other"], [6, key]])]))).status, 400);
  assert.equal((await post("/api/projects", cookie, headers)).status, 403);
  assert.deepEqual(destinations, []);
  const result = await post(path, cookie, headers, body);
  assert.equal(first(decode(unframe(await result.bytes()).messages[0]), 3), 1);
  assert.deepEqual(destinations, ["https://demo.kura.tuist.dev", "https://execution.tuist.dev"]);
  const interrupted = assert.rejects(post(path, cookie, headers, body), /fetch failed/);
  await within(blocked.promise);
  assert.equal((await post("/logout", cookie, headers)).status, 204);
  await within(interrupted);
  assert.equal(destinations.length, 3);
  assert.equal((await current(cookie)).status, 401);
  const cancelled = await start();
  await post("/device/cancel", cancelled);
  assert.equal((await poll(cancelled)).status, 410);
  const again = (await poll(await start())).headers.getSetCookie()[0].split(";")[0];
  storage = "grpcs://demo.kura.tuist.dev.example.org";
  assert.equal((await poll(await start())).status, 502);
  now += 91000;
  assert.equal((await current(again)).status, 401);
});

async function authorize(origin, change = () => {}) {
  const login = await fetch(`${origin}/login`, { redirect: "manual" });
  const url = new URL(login.headers.get("location"));
  assert.notEqual(url.origin, origin);
  assert.equal(url.searchParams.get("code_challenge_method"), "S256");
  change(url.searchParams);
  const grant = await fetch(url, { redirect: "manual" });
  return fetch(grant.headers.get("location"), { redirect: "manual",
    headers: { cookie: login.headers.get("set-cookie").split(";")[0] } });
}

test("OAuth binds state and S256 verifier to the login; sessions expire on the server", async t => {
  const origin = await gateway(t);
  assert.equal((await authorize(origin, p => p.set("state", "wrong"))).status, 403);
  assert.equal((await authorize(origin, p => p.set("code_challenge", "x".repeat(43)))).status, 403);
  const response = await authorize(origin);
  assert.equal(response.status, 303);
  assert.equal(response.headers.get("location"), "/");
  const session = response.headers.getSetCookie()[0];
  assert.match(session, /Max-Age=900; HttpOnly; SameSite=Strict/);
  assert.doesNotMatch(session, /Domain=/i);
  const headers = { cookie: session.split(";")[0] };
  const current = () => fetch(`${origin}/session`, { headers });
  assert.equal((await current()).status, 200);
  const later = Date.now() + 901000;
  t.mock.method(Date, "now", () => later);
  assert.equal((await current()).status, 401);
});

test("requires session, exact origin, CSRF and project; rejects frames and upstream overrides", async t => {
  const origin = await gateway(t);
  const session = `${origin}/session`;
  assert.equal((await fetch(session)).status, 401);
  const cookie = (await authorize(origin)).headers.getSetCookie()[0].split(";")[0];
  const response = await fetch(session, { headers: { cookie } });
  assert.match(response.headers.get("content-security-policy"), /frame-ancestors 'none'/);
  assert.equal((await fetch(session, { headers: { cookie, "sec-fetch-dest": "iframe" } })).status, 403);
  const info = await response.json();
  assert.deepEqual(Object.keys(info).sort(), ["csrf", "project"]);
  const headers = { cookie, origin, "sec-fetch-site": "same-origin", "x-project": info.project,
    "x-csrf-token": info.csrf, "content-type": "application/grpc-web+proto" };
  const route = `/executor/${crypto.randomUUID()}${execute}`;
  const post = (overrides, path = route) => fetch(origin + path, { method: "POST",
    headers: { ...headers, ...overrides }, body: frame([encode([])]) });
  assert.equal((await post({ cookie: "" })).status, 401);
  for (const bad of [{ origin: origin + "0" }, { "x-csrf-token": "bad" }, { "x-project": "other" },
    { "sec-fetch-site": "same-site" }, { "x-upstream": "http://127.0.0.1:1234" }]) {
    assert.equal((await post(bad)).status, 403);
  }
  assert.equal((await post({}, route + "?upstream=elsewhere")).status, 403);
  assert.equal((await post({}, route + "Other")).status, 400);
  assert.equal((await post({ "x-csrf-token": "bad" }, "/logout")).status, 403);
  assert.equal((await post({}, "/logout")).status, 204);
  assert.equal((await post({})).status, 401);
});

test("only unambiguous Action deadlines in (0, 30s] bound to the CAS digest are accepted", async () => {
  const limit = encode([[1, 30]]);
  for (const fields of [[], [[6, encode([])]], [[6, encode([[1, 30], [2, 1]])]],
    [[6, encode([[1, 31]])]], [[6, limit], [6, limit]], [[6, encode([[1, 1], [1, 40]])]]]) {
    const data = Buffer.from(encode(fields));
    const key = Buffer.from(encodeDigest(await digestOf(data)));
    assert.throws(() => actionLimit(key, data));
  }
  const data = Buffer.from(encode([[6, limit]]));
  const key = Buffer.from(encodeDigest(await digestOf(data)));
  assert.equal(actionLimit(key, data), 30000);
  assert.throws(() => actionLimit(key, Buffer.alloc(data.length)));
  assert.throws(() => requestDigest(execute, Buffer.from(encode([[6, key], [6, key]]))));
  assert.throws(() => requestDigest(execute, Buffer.from(encode([[1, "other"], [6, key]]))));
});

for (const abort of [true, false]) {
  test(`CancelOperation on ${abort ? "disconnect" : "server deadline"}`, { timeout: 5000 }, async t => {
    const ms = abort ? 30000 : 100;
    const action = encode([[6, encode([[1, Math.floor(ms / 1000)], [2, (ms % 1000) * 1e6]])]]);
    const key = encodeDigest(await digestOf(action));
    const cancelled = Promise.withResolvers();
    const upstream = await listen(t, grpcServer((req, res) => {
      assert.equal(req.headers.cookie, undefined);
      if (req.url === read) return res.end(frame([encode([[1, encode([[1, key], [2, action]])]])]));
      if (req.url === execute) {
        assert.equal(req.headers["grpc-timeout"], `${ms}m`);
        const update = frame([encode([[1, "operations/build"]])]);
        res.write(update.subarray(0, 3));
        setImmediate(() => res.write(update.subarray(3)));
        return;
      }
      assert.equal(req.url, "/google.longrunning.Operations/CancelOperation");
      new Response(req).bytes().then(body => cancelled.resolve(text(first(decode(unframe(body).messages[0]), 1))));
      res.end();
    }));
    const proxy = await listen(t, createServer((req, res) => forward(req, res, execute, address => {
      assert.equal(address, "http://127.0.0.1:50051");
      return connect(upstream);
    })));
    const controller = new AbortController();
    const response = await fetch(proxy, { method: "POST", signal: controller.signal,
      headers: { cookie: "private", "grpc-timeout": "1H" }, body: frame([encode([[6, key]])]) });
    if (abort) controller.abort();
    else assert.equal(unframe(await response.bytes()).trailers["grpc-status"], "4");
    assert.equal(await cancelled.promise, "operations/build");
  });
}

for (const kind of ["issuer", "preview"]) {
  test(`${kind}: stalled body receive aborts on disconnect and deadline`, { timeout: 10000 }, async t => {
    let server;
    if (kind === "issuer") {
      server = await startIssuer("http://127.0.0.1/callback");
    } else {
      const saved = { PORT: process.env.PORT, LOCAL_NATIVELINK: process.env.LOCAL_NATIVELINK,
        PINNED_LINENOISE: process.env.PINNED_LINENOISE, OUT_DIR: process.env.OUT_DIR };
      Object.assign(process.env, { PORT: "0", LOCAL_NATIVELINK: "0",
        PINNED_LINENOISE: "0", OUT_DIR: fileURLToPath(new URL("./", import.meta.url)) });
      t.after(() => {
        for (const [key, value] of Object.entries(saved)) {
          if (value === undefined) delete process.env[key];
          else process.env[key] = value;
        }
      });
      ({ server } = await import("./serve.mjs"));
      if (!server.listening) await once(server, "listening");
    }
    t.after(() => { server.close(); server.closeAllConnections(); });
    const origin = `http://127.0.0.1:${server.address().port}`;
    const path = kind === "issuer" ? "/token" : `/executor/${crypto.randomUUID()}${read}`;
    for (const disconnect of [true, false]) {
      const received = Promise.withResolvers();
      server.once("request", (req, res) => received.resolve({ req, res }));
      const client = await socket(t, origin);
      let reply = "";
      client.on("data", chunk => { reply += chunk; });
      const closed = once(client, "close");
      client.write(`POST ${path} HTTP/1.1\r\nHost: ${new URL(origin).host}\r\n` +
        "Content-Type: application/grpc-web+proto\r\nContent-Length: 1000\r\n\r\nx");
      const { req, res } = await within(received.promise);
      const aborted = new Promise(resolve => req.once("aborted", resolve));
      assert.equal(req.complete, false);
      assert.equal(res.writableEnded, false);
      const started = performance.now();
      if (disconnect) client.destroy();
      await within(Promise.all([aborted, closed]), disconnect ? 2000 : 7000);
      assert.equal(req.destroyed, true);
      assert.equal(req.complete, false);
      if (!disconnect) {
        assert.match(reply, /^HTTP\/1\.1 408 /);
        assert.ok(performance.now() - started < 6500);
      }
      assert.equal((await fetch(`${origin}${kind === "issuer" ? "/project" : "/index.html"}`)).status,
        kind === "issuer" ? 403 : 200);
    }
  });
}

for (const disconnect of [true, false]) {
  test(`backpressured drain aborts on ${disconnect ? "disconnect" : "deadline"}`, { timeout: 5000 }, async t => {
    const ms = disconnect ? 30000 : 1000;
    const action = encode([[6, encode([[1, Math.floor(ms / 1000)]])]]);
    const key = encodeDigest(await digestOf(action));
    const cancelled = Promise.withResolvers();
    const upstreamClosed = Promise.withResolvers();
    const upstream = await listen(t, grpcServer((req, res) => {
      if (req.url === read) return res.end(frame([encode([[1, encode([[1, key], [2, action]])]])]));
      if (req.url === execute) {
        req.stream.once("close", () => upstreamClosed.resolve());
        const update = frame([encode([[1, "operations/backpressure"], [2, Buffer.alloc(3 * 1024 * 1024)]])]);
        const write = () => {
          if (res.destroyed) return;
          if (res.write(update)) setImmediate(write);
          else res.once("drain", write);
        };
        write();
        return;
      }
      assert.equal(req.url, "/google.longrunning.Operations/CancelOperation");
      new Response(req).bytes().then(body => cancelled.resolve(text(first(decode(unframe(body).messages[0]), 1))));
      res.end();
    }));
    const blocked = Promise.withResolvers();
    const settled = Promise.withResolvers();
    let response;
    let clientSession;
    const proxy = await listen(t, createServer((req, res) => {
      response = res;
      const write = res.write.bind(res);
      res.write = (...args) => {
        const ready = write(...args);
        if (!ready) blocked.resolve();
        return ready;
      };
      forward(req, res, execute, () => {
        clientSession = connect(upstream);
        return clientSession;
      }).then(() => settled.resolve(), error => {
        res.destroy();
        settled.resolve(error);
      });
    }));
    const client = await socket(t, proxy);
    client.pause();
    const body = frame([encode([[6, key]])]);
    client.write(`POST / HTTP/1.1\r\nHost: ${new URL(proxy).host}\r\n` +
      `Connection: close\r\nContent-Length: ${body.length}\r\n\r\n`);
    client.write(body);
    await within(blocked.promise);
    await delay(50);
    assert.equal(response.writableNeedDrain, true);
    assert.equal(response.listenerCount("drain"), 1);
    if (disconnect) client.destroy();
    const error = await within(settled.promise);
    assert.equal(error, undefined);
    assert.equal(response.listenerCount("drain"), 0);
    assert.equal(await within(cancelled.promise), "operations/backpressure");
    await within(upstreamClosed.promise);
    assert.equal(clientSession.closed, true);
    if (!disconnect) {
      const chunks = [];
      client.on("data", chunk => chunks.push(chunk));
      const ended = once(client, "end");
      client.resume();
      await within(ended);
      const reply = Buffer.concat(chunks);
      assert.match(reply.subarray(-256).toString("latin1"), /grpc-status:4/);
      assert.match(reply.subarray(-256).toString("latin1"), /deadline exceeded/);
    }
  });
}
