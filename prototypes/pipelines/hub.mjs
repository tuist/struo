// What a job sees instead of GitHub: read-only access to
// repositories and the API, plus the artifact and cache services. Requests
// that would write to GitHub are refused and logged.
import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

const [address, port, root] = process.argv.slice(2);
const HUB = `http://struo.ghe.com:${port}`;
const blobs = path.join(root, "blobs");
fs.mkdirSync(blobs, { recursive: true });
const artifacts = new Map();
const caches = new Map();
const api = new Map();
const log = (...parts) => fs.appendFileSync(path.join(root, "hub.log"), `${new Date().toISOString()} ${parts.join(" ")}\n`);

const blob = (id) => path.join(blobs, id.replace(/[^a-z0-9-]/g, ""));
const signed = (id) => `${HUB}/blob/${id}?sig=local`;
const read = async (request) => {
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  return Buffer.concat(chunks);
};
const json = (response, value, status = 200) => {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(value));
};

// Scopes artifacts to the run named in the job's runtime token.
function runOf(request) {
  try {
    const claims = JSON.parse(Buffer.from(request.headers.authorization.split(".")[1], "base64url"));
    return claims.scp.split(":")[1];
  } catch {
    return "none";
  }
}

const services = {
  CreateArtifact(body, run) {
    const id = randomUUID();
    artifacts.set(`${run}/${body.name}`, { id, name: body.name, number: String(artifacts.size + 1), body });
    return { ok: true, signed_upload_url: signed(id) };
  },
  FinalizeArtifact(body, run) {
    const artifact = artifacts.get(`${run}/${body.name}`);
    Object.assign(artifact, { size: body.size, hash: body.hash, done: true });
    return { ok: true, artifact_id: artifact.number };
  },
  ListArtifacts(body, run) {
    const wanted = body.name_filter?.value ?? body.name_filter;
    const id = body.id_filter?.value ?? body.id_filter;
    const found = [...artifacts].filter(([key, artifact]) => key.startsWith(`${run}/`) && artifact.done && (!wanted || artifact.name === wanted) && (!id || artifact.number === String(id)));
    return { artifacts: found.map(([, artifact]) => ({ workflow_run_backend_id: artifact.body.workflow_run_backend_id, workflow_job_run_backend_id: artifact.body.workflow_job_run_backend_id, database_id: artifact.number, name: artifact.name, size: String(artifact.size), created_at: new Date().toISOString(), digest: artifact.hash })) };
  },
  GetSignedArtifactURL(body, run) {
    return { signed_url: signed(artifacts.get(`${run}/${body.name}`).id) };
  },
  DeleteArtifact(body, run) {
    artifacts.delete(`${run}/${body.name}`);
    return { ok: true, artifact_id: "1" };
  },
  // Caches never leave the run, so one run cannot poison another.
  CreateCacheEntry(body, run) {
    const key = `${run}/${body.version}/${body.key}`;
    if (caches.has(key)) return { ok: false, signed_upload_url: "" };
    const id = randomUUID();
    caches.set(key, { id, key: body.key, version: body.version, run });
    return { ok: true, signed_upload_url: signed(id) };
  },
  FinalizeCacheEntryUpload(body, run) {
    const entry = caches.get(`${run}/${body.version}/${body.key}`);
    entry.done = true;
    return { ok: true, entry_id: "1" };
  },
  GetCacheEntryDownloadURL(body, run) {
    const done = [...caches.values()].filter((entry) => entry.run === run && entry.version === body.version && entry.done).reverse();
    const hit = done.find((entry) => entry.key === body.key) ?? [body.key, ...(body.restore_keys || [])].map((prefix) => done.find((entry) => entry.key.startsWith(prefix))).find(Boolean);
    log("cache", hit ? "hit" : "miss", body.key);
    return hit ? { ok: true, signed_download_url: signed(hit.id), matched_key: hit.key } : { ok: false, signed_download_url: "", matched_key: "" };
  },
};

async function storage(request, response, url) {
  const id = url.pathname.split("/")[2];
  const file = blob(id);
  if (request.method === "PUT") {
    const part = url.searchParams.get("comp");
    const block = (name) => `${file}.${createHash("sha256").update(name).digest("hex")}`;
    if (part === "blocklist") {
      const names = [...(await read(request)).toString().matchAll(/<(?:Latest|Uncommitted|Committed)>([^<]*)</g)].map((match) => match[1]);
      const out = fs.createWriteStream(file);
      for (const name of names) await pipeline(fs.createReadStream(block(name)), out, { end: false });
      await new Promise((resolve) => out.end(resolve));
      for (const name of new Set(names)) fs.rmSync(block(name));
    } else {
      await pipeline(request, fs.createWriteStream(part === "block" ? block(url.searchParams.get("blockid")) : file));
    }
    response.writeHead(201, { etag: '"1"', "last-modified": new Date().toUTCString(), "x-ms-request-id": randomUUID(), "x-ms-version": "2024-11-04" });
    return response.end();
  }
  if (!fs.existsSync(file)) return json(response, {}, 404);
  const size = fs.statSync(file).size;
  const range = /bytes=(\d+)-(\d*)/.exec(request.headers.range || request.headers["x-ms-range"] || "");
  const start = range ? Number(range[1]) : 0;
  const end = range && range[2] ? Math.min(Number(range[2]), size - 1) : size - 1;
  const headers = { "content-length": Math.max(0, end - start + 1), "content-type": "application/zip", etag: '"1"', "accept-ranges": "bytes", "last-modified": new Date().toUTCString(), "x-ms-blob-type": "BlockBlob" };
  if (range) headers["content-range"] = `bytes ${start}-${end}/${size}`;
  response.writeHead(range ? 206 : 200, headers);
  if (request.method === "HEAD" || size === 0) return response.end();
  await pipeline(fs.createReadStream(file, { start, end }), response);
}

// Credentials from the job are dropped: it only holds a placeholder.
async function forward(request, response, target, body) {
  const headers = {};
  for (const name of ["accept", "content-type", "content-encoding", "git-protocol", "user-agent", "x-github-api-version"]) if (request.headers[name]) headers[name] = request.headers[name];
  // Only reads of the API carry the token; `fetch` drops it on a redirect elsewhere.
  if (process.env.HUB_TOKEN && target.startsWith("https://api.github.com/")) headers.authorization = `Bearer ${process.env.HUB_TOKEN}`;
  const upstream = await fetch(target, { method: request.method, headers, body, redirect: "follow" });
  response.writeHead(upstream.status, Object.fromEntries(["content-type", "link", "x-ratelimit-remaining"].filter((name) => upstream.headers.get(name)).map((name) => [name, upstream.headers.get(name).replaceAll("https://api.github.com", `${HUB}/api/v3`)])));
  if (upstream.body) await pipeline(Readable.fromWeb(upstream.body), response);
  else response.end();
  return upstream.status;
}

http.createServer(async (request, response) => {
  const url = new URL(request.url, HUB);
  try {
    const call = /^\/twirp\/github\.actions\.results\.api\.v1\.\w+\/(\w+)$/.exec(url.pathname);
    if (call) {
      const run = runOf(request);
      const body = JSON.parse(await read(request));
      log("results", call[1], run, body.name || body.key || "");
      return services[call[1]] ? json(response, services[call[1]](body, run)) : json(response, { code: "unimplemented" }, 501);
    }
    if (url.pathname.startsWith("/blob/")) return await storage(request, response, url);
    if (request.method === "GET" && url.pathname === "/identity-token") {
      const audience = url.searchParams.get("audience") ?? "";
      const allowed = process.env.HUB_IDENTITY_URL && (process.env.HUB_AUDIENCES || "").split(" ").filter(Boolean).includes(audience);
      log(allowed ? "identity" : "REFUSED identity", url.searchParams.get("job"), audience);
      if (!allowed) return json(response, { message: "No identity token for this audience" }, 403);
      const source = new URL(process.env.HUB_IDENTITY_URL);
      source.searchParams.set("audience", audience);
      const minted = await fetch(source, { headers: { authorization: `Bearer ${process.env.HUB_IDENTITY_TOKEN}` } });
      return json(response, minted.ok ? { value: (await minted.json()).value } : { message: "GitHub refused the identity token" }, minted.status);
    }
    if (url.pathname.startsWith("/api/")) {
      if (!["GET", "HEAD"].includes(request.method)) {
        log("REFUSED", request.method, url.pathname);
        return json(response, { message: "This run has no credential that can write to GitHub" }, 403);
      }
      const target = `https://api.github.com${url.pathname.replace(/^\/api\/v3/, "")}${url.search}`;
      const status = await forward(request, response, target);
      return log("api", request.method, url.pathname, status);
    }
    if (request.method === "GET" && url.pathname.endsWith("/info/refs") && url.searchParams.get("service") === "git-upload-pack") return void log("git", url.pathname, await forward(request, response, `https://github.com${url.pathname}${url.search}`));
    if (request.method === "POST" && url.pathname.endsWith("/git-upload-pack")) return void (await forward(request, response, `https://github.com${url.pathname}`, await read(request)));
    if (["GET", "HEAD"].includes(request.method) && !url.pathname.endsWith("/info/refs")) return void log("web", url.pathname, await forward(request, response, `https://github.com${url.pathname}${url.search}`));
    log("REFUSED", request.method, url.pathname, url.search);
    json(response, { message: "read-only" }, 403);
  } catch (error) {
    log("ERROR", request.method, url.pathname, error.message);
    if (!response.headersSent) json(response, { message: error.message }, 500);
    else response.destroy();
  }
}).listen(Number(port), address);
