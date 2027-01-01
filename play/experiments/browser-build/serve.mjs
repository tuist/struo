import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { createExecutor } from "../../../packages/js/lib/reapi-executor.mjs";
import { commands } from "./commands.mjs";

// Local preview only. Each page gets its own short-lived, in-memory executor.
const sessions = new Map();
const native = process.env.LOCAL_NATIVELINK === "1";
const host = `127.0.0.1:${process.env.PORT}`;
const types = { html: "text/html", js: "text/javascript", mjs: "text/javascript", wasm: "application/wasm" };
createServer(async (req, res) => {
  try {
    if (native && req.headers.host !== host) return res.writeHead(403).end();
    const path = new URL(req.url, "http://localhost").pathname;
    if (req.method === "GET") {
      const file = path === "/" ? "index.html" : path.slice(1);
      if (!/^[\w-]+\.(html|m?js|wasm)$/.test(file)) return res.writeHead(404).end();
      const bytes = await readFile(`${process.env.OUT_DIR}/${file}`);
      res.writeHead(200, { "Content-Type": types[file.split(".").pop()], "Cache-Control": "no-store" });
      const mode = native ? "data-native" : "data-remote";
      return res.end(file === "index.html" ? bytes.toString().replace('<html lang="en">', `<html lang="en" ${mode}>`) : bytes);
    }
    const id = path.match(/^\/executor\/([a-f0-9-]{36})\//)?.[1];
    if (req.method !== "POST" || !id || req.headers["content-type"] !== "application/grpc-web+proto") {
      return res.writeHead(400).end();
    }
    if (!(Number(req.headers["content-length"]) <= 65536)) return res.writeHead(413).end();
    if (native) {
      if (req.headers.origin !== `http://${host}` || req.headers["sec-fetch-site"] !== "same-origin") return res.writeHead(403).end();
      const { forward } = await import("./native.mjs");
      return await forward(req, res, path.slice(`/executor/${id}`.length));
    }
    if (!sessions.has(id)) {
      if (sessions.size >= 16) sessions.delete(sessions.keys().next().value);
      sessions.set(id, { executor: createExecutor({ commands }), remaining: 2 ** 20 });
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
    res.writeHead(400).end();
  }
}).listen(Number(process.env.PORT), "127.0.0.1");
