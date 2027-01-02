import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { createExecutor } from "../../../packages/js/lib/reapi-executor.mjs";
import { commands } from "./commands.mjs";

// Local preview only. Each page gets its own short-lived, in-memory executor.
const sessions = new Map();
const project = process.env.TUIST_BUILD_PROJECT;
if (project && process.env.LOCAL_NATIVELINK === "1") throw Error("Choose one executor");
const native = !!project || process.env.LOCAL_NATIVELINK === "1";
const pinned = process.env.PINNED_LINENOISE === "1";
if (pinned && native) throw Error("Choose one executor");
const fixture = pinned && (await import(`${process.env.OUT_DIR}/fixture.mjs`)).default;
const restricted = pinned && (await import("./pinned.mjs")).pinnedCommands;
const library = (pinned || native) && await import("./library.mjs");
const gateway = native && await (await import("./gateway.mjs")).createGateway(process.env.PORT, { project });
const types = { html: "text/html", js: "text/javascript", mjs: "text/javascript", wasm: "application/wasm" };
export const server = createServer({ requestTimeout: 5000, connectionsCheckingInterval: 500 }, async (req, res) => {
  try {
    if (gateway) {
      await gateway.handle(req, res);
      if (req.method !== "GET" || res.writableEnded) return;
    }
    const path = new URL(req.url, "http://localhost").pathname;
    if (req.method === "GET") {
      if (library && path === "/library.json") {
        return res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ files: library.files, machine: library.machine }));
      }
      const file = path === "/" ? "index.html" : path.slice(1);
      if (!/^[\w-]+\.(html|m?js|wasm)$/.test(file)) return res.writeHead(404).end();
      const bytes = await readFile(`${process.env.OUT_DIR}/${file}`);
      res.writeHead(200, { "Content-Type": types[file.split(".").pop()], "Cache-Control": "no-store" });
      const mode = pinned ? "data-pinned" : project ? "data-native data-device" : native ? "data-native" : "data-remote";
      return res.end(file === "index.html" ? bytes.toString().replace('<html lang="en">', `<html lang="en" ${mode}>`) : bytes);
    }
    const id = path.match(/^\/executor\/([a-f0-9-]{36})\//)?.[1];
    if (req.method !== "POST" || !id || req.headers["content-type"] !== "application/grpc-web+proto") {
      return res.writeHead(400).end();
    }
    if (!(Number(req.headers["content-length"]) <= 65536)) return res.writeHead(413).end();
    if (!sessions.has(id)) {
      if (sessions.size >= 16) sessions.delete(sessions.keys().next().value);
      sessions.set(id, { executor: createExecutor({ commands: pinned ? restricted({ ...fixture, ...library.files }) : commands }), remaining: 2 ** 20 });
      setTimeout(() => sessions.delete(id), 900000).unref();
    }
    const session = sessions.get(id);
    session.remaining -= Number(req.headers["content-length"]) + 256;
    if (session.remaining < 0) return res.writeHead(429).end();
    const body = await new Response(req).arrayBuffer();
    const reply = await session.executor.fetch(path, { body });
    console.log(path.split("/").pop(), session.executor.stats);
    res.writeHead(reply.status, { "Content-Type": reply.headers.get("content-type") });
    res.end(new Uint8Array(await reply.arrayBuffer()));
  } catch {
    if (res.headersSent) return res.destroy();
    res.writeHead(400).end();
  }
}).listen(Number(process.env.PORT), "127.0.0.1");
if (gateway) server.once("close", gateway.close);
