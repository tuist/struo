# What runs inside a job's machine. These programs know processes, files and
# the names of GitHub's command files; which step runs, and with what, is
# decided in github_jobs.star.

_GITHUB_WORK = "/home/runner/work"
_GITHUB_TOOLS = "/opt/struo"

# Jobs talk to a small service in their own machine instead of GitHub. It reads
# public repositories without a credential and keeps the run's artifacts. The
# name ends in `.ghe.com` because GitHub's own actions refuse to use artifacts
# with any other server that is not github.com.
_GITHUB_SERVER = "http://struo.ghe.com:7788"

# Actions such as actions/checkout refuse to start without a token. The service
# ignores this one, so it opens nothing.
_GITHUB_TOKEN = "struo-no-credential"

# Runs one operation: node runner.mjs <spec.json> <result.json> [archives...]
_GITHUB_RUNNER = r'''import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

const TOOLS = "/opt/struo";
const COMMANDS = { output: "GITHUB_OUTPUT", env: "GITHUB_ENV", path: "GITHUB_PATH", state: "GITHUB_STATE", summary: "GITHUB_STEP_SUMMARY" };
const TAIL = 16 * 1024;
const [specFile, resultFile, ...inputs] = process.argv.slice(2);
const spec = JSON.parse(fs.readFileSync(specFile, "utf8"));
// GitHub's machines set this and most images don't, which makes some programs,
// such as Elixir, print a warning that breaks a step reading their output.
process.env.LANG ??= "C.UTF-8";
const work = spec.work;
const temp = `${work}/_temp`;
const commands = `${temp}/_runner_file_commands`;

const finish = (result) => fs.writeFileSync(resultFile, JSON.stringify({ exit: 0, ...result }));
const must = (program, ...args) => {
  const done = spawnSync(program, args, { encoding: "utf8" });
  if (done.status !== 0) throw new Error(`${program} ${args.join(" ")}: ${done.error?.message ?? done.stderr}`);
  return done.stdout;
};

function environment(files) {
  const arch = process.arch === "arm64" ? "ARM64" : "X64";
  const root = process.getuid() === 0;
  const token = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
  const env = {
    ...process.env,
    HOME: root ? "/root" : "/home/runner", USER: root ? "root" : "runner",
    RUNNER_OS: "Linux", RUNNER_ARCH: arch, RUNNER_NAME: "struo", RUNNER_ENVIRONMENT: "self-hosted",
    RUNNER_TEMP: temp, RUNNER_TOOL_CACHE: spec.tools, AGENT_TOOLSDIRECTORY: spec.tools, RUNNER_WORKSPACE: path.dirname(spec.workspace),
    ACTIONS_RUNTIME_TOKEN: `${token({ alg: "none" })}.${token({ scp: "Actions.Results:run:job", ac: "[]", nbf: 0, exp: 4102444800 })}.none`,
    ACTIONS_RESULTS_URL: `${spec.server}/`, ACTIONS_CACHE_SERVICE_V2: "true",
    ...spec.env, ...files,
  };
  env.PATH = [...(spec.path ?? []), env.PATH].join(":");
  return env;
}

function commandFiles() {
  const env = {};
  for (const [name, variable] of Object.entries(COMMANDS)) {
    env[variable] = `${commands}/${name}_${spec.id}`;
    fs.writeFileSync(env[variable], "");
  }
  const read = () => Object.fromEntries(Object.entries(COMMANDS).map(([name, variable]) => [name, fs.readFileSync(env[variable], "utf8")]));
  return { env, read };
}

// Acts on the commands a step prints, such as `::set-output name=x::1`, and
// returns the lines to show. Older actions still use them instead of files.
function interpreter(env) {
  let paused = null;
  const plain = (text) => text.replaceAll("%0D", "\r").replaceAll("%0A", "\n").replaceAll("%3A", ":").replaceAll("%2C", ",").replaceAll("%25", "%");
  return (line) => {
    const [, name, properties, value] = /^::([^\s:]+)(?: (.*?))?::(.*?)\r?\n?$/.exec(line) ?? [];
    if (!name || (paused && name !== paused)) return line;
    if (paused) paused = null;
    else if (name === "stop-commands") paused = value;
    else if (name === "set-output" || name === "save-state") {
      const key = /(?:^|,)name=([^,]*)/.exec(properties ?? "")?.[1];
      const end = `end_${Math.random().toString(36).slice(2)}`;
      if (key) fs.appendFileSync(env[name === "set-output" ? "GITHUB_OUTPUT" : "GITHUB_STATE"], `${plain(key)}<<${end}\n${plain(value)}\n${end}\n`);
    } else if (name === "error" || name === "warning" || name === "notice") return `${name}: ${plain(value)}\n`;
    else if (name === "group") return `${plain(value)}\n`;
    else if (!["debug", "add-mask", "endgroup", "add-matcher", "remove-matcher", "echo"].includes(name)) return line;
    return "";
  };
}

// Minutes until the job's own time limit. The steps that clean up after it
// get as long as GitHub gives them.
function remaining() {
  const left = (Number(fs.readFileSync(`${TOOLS}/deadline`, "utf8")) - Date.now()) / 60000;
  return left > 0 ? left : 5;
}

// Runs a step's process. The step ends when that process does, even if it
// leaves others in the background.
function step(program, args, cwd) {
  const files = commandFiles();
  const minutes = Math.min(Number(spec.timeout) || 360, remaining());
  return new Promise((resolve) => {
    let tail = "";
    let timedOut = false;
    let timer;
    const streams = [];
    const end = (exit) => {
      clearTimeout(timer);
      for (const flush of streams) flush();
      finish({ exit, tail: exit === 0 ? "" : tail, files: files.read() });
      resolve();
    };
    const env = environment(files.env);
    const child = spawn(program, typeof args === "function" ? args(env) : args, { cwd, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
    const interpret = interpreter(files.env);
    const show = (target, text) => {
      target.write(text);
      tail = (tail + text).slice(-TAIL);
    };
    const keep = (source, target) => {
      let partial = "";
      source.setEncoding("utf8").on("data", (chunk) => {
        const lines = (partial + chunk).split(/(?<=\n)/);
        partial = lines.at(-1).endsWith("\n") ? "" : lines.pop();
        show(target, lines.map(interpret).join(""));
      });
      streams.push(() => show(target, partial && interpret(partial)));
    };
    keep(child.stdout, process.stdout);
    keep(child.stderr, process.stderr);
    child.on("error", (error) => {
      show(process.stderr, `${program}: ${error.message}\n`);
      end(127);
    });
    child.on("exit", (code, signal) => setTimeout(() => {
      if (timedOut) show(process.stderr, `The step ran longer than ${Math.round(minutes)} minutes.\n`);
      end(timedOut ? 124 : code ?? (signal ? 137 : 1));
    }, 100));
    timer = setTimeout(() => {
      timedOut = true;
      try { process.kill(-child.pid, "SIGKILL"); } catch {}
    }, minutes * 60000);
  });
}

const NETWORK = "github_network";
const available = (...programs) => programs.every((program) => spawnSync("sh", ["-c", `command -v ${program}`]).status === 0);

// A new machine is an overlay with a small `/tmp` in memory. On GitHub both are
// on a normal disk: jobs put gigabytes in `/tmp`, and neither Docker nor a
// sandbox can put an overlay on top of another one. The file grows as it fills.
function addDisk() {
  spawnSync("umount", ["-l", "/tmp"]);
  fs.mkdirSync("/tmp", { recursive: true });
  if (available("mkfs.ext4")) {
    const disk = "/var/lib/docker.img";
    must("truncate", "-s", "30G", disk);
    must("mkfs.ext4", "-q", disk);
    fs.mkdirSync("/var/lib/docker", { recursive: true });
    must("mount", "-o", "loop", disk, "/var/lib/docker");
    for (const [name, directory] of [[".containerd", "/var/lib/containerd"], [".tmp", "/tmp"]]) {
      for (const each of [`/var/lib/docker/${name}`, directory]) fs.mkdirSync(each, { recursive: true });
      must("mount", "--bind", `/var/lib/docker/${name}`, directory);
    }
  }
  fs.chmodSync("/tmp", 0o1777);
}

// Images for jobs bring Docker, but nothing in a new machine has started it.
async function startDocker() {
  if (!available("dockerd", "iptables", "mkfs.ext4")) return;
  if (!fs.existsSync("/sys/fs/cgroup/cgroup.controllers")) must("mount", "-t", "cgroup2", "none", "/sys/fs/cgroup");
  const log = fs.openSync("/var/log/dockerd.log", "a");
  spawn("dockerd", [], { detached: true, stdio: ["ignore", log, log] }).unref();
  for (let attempt = 0; spawnSync("docker", ["info"]).status !== 0; attempt++) {
    if (attempt === 150) throw new Error(`Docker did not start: ${fs.readFileSync("/var/log/dockerd.log", "utf8").slice(-TAIL)}`);
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  fs.chmodSync("/var/run/docker.sock", 0o666);
  must("docker", "network", "create", NETWORK);
}

// Splits what a workflow wrote as one string the way a shell does, without
// expanding anything in it.
function words(text) {
  return [...(text ?? "").matchAll(/(?:"(?:\\.|[^"\\])*"|'[^']*'|\\.|[^\s"'\\])+/gs)].map(([word]) =>
    word.replace(/"((?:\\.|[^"\\])*)"|'([^']*)'|\\(.)/gs, (_, double, single, escaped) => single ?? escaped ?? double.replace(/\\(["\\$`])/g, "$1")));
}

function shell(name, script) {
  const known = {
    bash: ["bash", "--noprofile", "--norc", "-e", "-o", "pipefail", script],
    sh: ["sh", "-e", script],
    python: ["python3", script],
    pwsh: ["pwsh", "-command", `. '${script}'`],
  };
  if (!name) return spawnSync("bash", ["-c", "true"]).status === 0 ? ["bash", "-e", script] : ["sh", "-e", script];
  return known[name] ?? name.split(" ").filter(Boolean).map((part) => part.replace("{0}", script));
}

const operations = {
  // Runs as root, before anything a workflow says.
  async start() {
    for (const directory of [spec.workspace, commands, `${TOOLS}/artifacts`, `${temp}/_github_workflow`, `${work}/_actions`, spec.tools]) fs.mkdirSync(directory, { recursive: true });
    fs.writeFileSync(`${TOOLS}/deadline`, String(Date.now() + (Number(spec.timeout) || 360) * 60000));
    fs.writeFileSync(`${temp}/_github_workflow/event.json`, JSON.stringify(spec.event, null, 2));
    if (spec.user === "runner") {
      if (spawnSync("id", ["runner"]).status !== 0) {
        must("useradd", "--create-home", "--shell", "/bin/bash", "runner");
        fs.mkdirSync("/etc/sudoers.d", { recursive: true });
        fs.writeFileSync("/etc/sudoers.d/runner", "runner ALL=(ALL) NOPASSWD:ALL\n");
      }
      must("chown", "runner:runner", "/home/runner");
      must("chown", "-R", "runner:runner", work);
      must("chmod", "-R", "a+rwX", spec.tools, "/usr/local/bin");
    }
    addDisk();
    await startDocker();
    fs.appendFileSync("/etc/hosts", `\n127.0.0.1 ${new URL(spec.server).hostname}\n`);
    const log = fs.openSync("/var/log/struo-service.log", "a");
    spawn(process.execPath, [`${TOOLS}/service.mjs`, spec.server, `${TOOLS}/artifacts`, ...inputs], { detached: true, stdio: ["ignore", log, log] }).unref();
    for (let attempt = 0; ; attempt++) {
      const up = await new Promise((resolve) => http.get(`${spec.server}/ready`, (response) => resolve(response.resume().statusCode === 200)).on("error", () => resolve(false)));
      if (up) break;
      if (attempt === 100) throw new Error(`the job's service did not start: ${fs.readFileSync("/var/log/struo-service.log", "utf8")}`);
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    finish({});
  },

  // Starts a job's service containers and waits until they are healthy.
  async services() {
    const services = {};
    for (const [name, service] of Object.entries(spec.services)) {
      const flags = ["run", "--detach", "--name", `service-${name}`, "--network", NETWORK, "--network-alias", name];
      for (const port of service.ports) flags.push("--publish", port);
      for (const volume of service.volumes) flags.push("--volume", volume);
      for (const [key, value] of Object.entries(service.env)) flags.push("--env", `${key}=${value}`);
      services[name] = { id: must("docker", ...flags, ...words(service.options), service.image).trim().split("\n").pop(), network: NETWORK, ports: {} };
    }
    for (const [name, service] of Object.entries(services)) {
      for (;;) {
        const state = JSON.parse(must("docker", "inspect", "--format", "{{json .State}}", service.id));
        if (state.Running && (!state.Health || state.Health.Status === "healthy")) break;
        if (!state.Running || state.Health.Status === "unhealthy") {
          const logs = spawnSync("docker", ["logs", "--tail", "50", service.id], { encoding: "utf8" });
          throw new Error(`The service \`${name}\` ${state.Running ? "is unhealthy" : "stopped"}:\n${logs.stdout}${logs.stderr}`);
        }
        await new Promise((resolve) => setTimeout(resolve, 500));
      }
      for (const line of must("docker", "port", service.id).split("\n")) {
        const [, inside, outside] = /^(\d+)\/\w+ -> .*:(\d+)$/.exec(line) ?? [];
        if (inside) service.ports[inside] = outside;
      }
    }
    finish({ services });
  },

  // An action or step that is a container.
  async container() {
    let image = spec.image;
    if (spec.build) {
      image = `struo-action-${spec.id}`;
      const built = spawnSync("docker", ["build", "--tag", image, "--file", spec.build, path.dirname(spec.build)], { encoding: "utf8" });
      if (built.status !== 0) {
        const tail = (built.stdout + built.stderr).slice(-TAIL);
        process.stderr.write(tail);
        return finish({ exit: 1, tail, files: commandFiles().read() });
      }
    }
    const inside = { [spec.workspace]: "/github/workspace", [`${temp}/_github_workflow`]: "/github/workflow", [commands]: "/github/file_commands", [temp]: "/github/runner_temp" };
    const translate = (value) => {
      const from = Object.keys(inside).find((directory) => value === directory || value.startsWith(`${directory}/`));
      return from ? inside[from] + value.slice(from.length) : value;
    };
    const flags = ["run", "--rm", "--network", NETWORK, "--add-host", `${new URL(spec.server).hostname}:host-gateway`, "--workdir", "/github/workspace", "--volume", "/var/run/docker.sock:/var/run/docker.sock"];
    for (const [outside, target] of Object.entries(inside)) flags.push("--volume", `${outside}:${target}`);
    if (spec.entrypoint) flags.push("--entrypoint", spec.entrypoint);
    // Only what the workflow and GitHub define: the machine's own PATH and
    // home mean nothing in the container.
    const own = new Set(Object.keys(process.env).filter((name) => !(name in spec.env)));
    await step("docker", (env) => {
      const values = { ...env, HOME: "/github/home" };
      for (const [name, value] of Object.entries(values)) if (!own.has(name) || name === "HOME") flags.push("--env", `${name}=${translate(value)}`);
      return [...flags, image, ...(typeof spec.args === "string" ? words(spec.args) : spec.args)];
    }, spec.workspace);
  },

  async actions() {
    spec.directories.forEach((directory, index) => {
      fs.mkdirSync(directory, { recursive: true });
      must("tar", "-xf", inputs[index], "-C", directory);
    });
    finish({});
  },

  async hash() {
    const hashes = {};
    for (const key of spec.patterns) {
      const files = new Set();
      for (const pattern of JSON.parse(key)) {
        const exclude = pattern.startsWith("!");
        for (const file of fs.globSync(exclude ? pattern.slice(1) : pattern, { cwd: spec.workspace })) exclude ? files.delete(file) : files.add(file);
      }
      const digest = createHash("sha256");
      let count = 0;
      for (const file of [...files].sort()) {
        const full = path.resolve(spec.workspace, file);
        if (!fs.statSync(full, { throwIfNoEntry: false })?.isFile()) continue;
        digest.update(createHash("sha256").update(fs.readFileSync(full)).digest());
        count++;
      }
      hashes[key] = count ? digest.digest("hex") : "";
    }
    finish({ hashes });
  },

  async run() {
    const script = `${commands}/${spec.id}.sh`;
    fs.writeFileSync(script, spec.script);
    const [program, ...args] = shell(spec.shell, script);
    const directory = path.resolve(spec.workspace, spec.directory || ".");
    if (!fs.existsSync(directory)) {
      const tail = `The working directory ${directory} does not exist.\n`;
      process.stderr.write(tail);
      return finish({ exit: 1, tail, files: commandFiles().read() });
    }
    await step(program, args, directory);
  },

  // Actions run on this Node.js, never on one a step installed.
  async node() {
    await step(process.execPath, [spec.script], spec.workspace);
  },

  // Runs as root, after the last step.
  async end() {
    const [artifacts] = inputs;
    fs.mkdirSync(artifacts, { recursive: true });
    fs.cpSync(`${TOOLS}/artifacts`, artifacts, { recursive: true });
    const refused = fs.readFileSync("/var/log/struo-service.log", "utf8").split("\n").filter((line) => line.startsWith("Refused"));
    if (refused.length) console.log(refused.join("\n"));
    finish({ refused });
  },
};

try {
  await operations[spec.op]();
} catch (error) {
  console.error(error.stack);
  finish({ exit: 1, tail: String(error.message), files: Object.fromEntries(Object.keys(COMMANDS).map((name) => [name, ""])), hashes: {} });
}
// Background processes of a step may still hold its output open.
process.exit(0);
'''

# node service.mjs <address> <own artifacts> [artifacts of earlier jobs...]
_GITHUB_SERVICE = r'''import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

const [address, own, ...earlier] = process.argv.slice(2);
fs.mkdirSync(own, { recursive: true });
const artifacts = new Map();
for (const directory of earlier.map((directory) => path.resolve(directory))) {
  for (const artifact of JSON.parse(fs.readFileSync(path.join(directory, "index.json"), "utf8"))) artifacts.set(artifact.name, { ...artifact, directory });
}
const save = () => fs.writeFileSync(path.join(own, "index.json"), JSON.stringify([...artifacts.values()].filter((artifact) => artifact.directory === own && artifact.done)));
save();

const signed = (id) => `${address}/blob/${id}?sig=local`;
const blob = (id) => path.join([...artifacts.values()].find((artifact) => artifact.id === id)?.directory ?? own, id.replace(/[^a-z0-9-]/g, ""));
const read = async (request) => {
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  return Buffer.concat(chunks);
};
const json = (response, value, status = 200) => {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(value));
};

const results = {
  CreateArtifact(body) {
    const id = randomUUID();
    artifacts.set(body.name, { id, number: String(Date.now()), name: body.name, run: body.workflow_run_backend_id, job: body.workflow_job_run_backend_id, directory: own });
    return { ok: true, signed_upload_url: signed(id) };
  },
  FinalizeArtifact(body) {
    const artifact = artifacts.get(body.name);
    Object.assign(artifact, { size: String(body.size), hash: body.hash, created: new Date().toISOString(), done: true });
    save();
    return { ok: true, artifact_id: artifact.number };
  },
  ListArtifacts(body) {
    const name = body.name_filter?.value ?? body.name_filter;
    const id = body.id_filter?.value ?? body.id_filter;
    const found = [...artifacts.values()].filter((artifact) => artifact.done && (!name || artifact.name === name) && (!id || artifact.number === String(id)));
    return { artifacts: found.map((artifact) => ({ workflow_run_backend_id: artifact.run, workflow_job_run_backend_id: artifact.job, database_id: artifact.number, name: artifact.name, size: artifact.size, created_at: artifact.created, digest: artifact.hash })) };
  },
  GetSignedArtifactURL: (body) => ({ signed_url: signed(artifacts.get(body.name).id) }),
  DeleteArtifact(body) {
    const artifact = artifacts.get(body.name);
    artifacts.delete(body.name);
    save();
    return { ok: true, artifact_id: artifact?.number ?? "0" };
  },
  // Nothing is shared between runs, so there is never an entry to restore.
  CreateCacheEntry: () => ({ ok: false, signed_upload_url: "" }),
  FinalizeCacheEntryUpload: () => ({ ok: false, entry_id: "0" }),
  GetCacheEntryDownloadURL: () => ({ ok: false, signed_download_url: "", matched_key: "" }),
};

async function storage(request, response, url) {
  const file = blob(url.pathname.split("/")[2]);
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

// Passes a read on to GitHub without the job's credentials.
async function forward(request, response, target, body) {
  const headers = {};
  for (const name of ["accept", "content-type", "content-encoding", "git-protocol", "user-agent", "x-github-api-version"]) if (request.headers[name]) headers[name] = request.headers[name];
  const upstream = await fetch(target, { method: request.method, headers, body });
  const kept = {};
  for (const name of ["content-type", "link", "x-ratelimit-remaining"]) if (upstream.headers.get(name)) kept[name] = upstream.headers.get(name).replaceAll("https://api.github.com", `${address}/api/v3`);
  response.writeHead(upstream.status, kept);
  if (upstream.body) await pipeline(Readable.fromWeb(upstream.body), response);
  else response.end();
}

const server = http.createServer(async (request, response) => {
  const url = new URL(request.url, address);
  const get = ["GET", "HEAD"].includes(request.method);
  try {
    if (url.pathname === "/ready") return json(response, {});
    const call = /^\/twirp\/github\.actions\.results\.api\.v1\.\w+\/(\w+)$/.exec(url.pathname);
    if (call) return results[call[1]] ? json(response, results[call[1]](JSON.parse(await read(request)))) : json(response, { code: "unimplemented" }, 501);
    if (url.pathname.startsWith("/blob/")) return await storage(request, response, url);
    if (url.pathname.startsWith("/api/") && get) return await forward(request, response, `https://api.github.com${url.pathname.replace(/^\/api\/v3/, "")}${url.search}`);
    if (request.method === "POST" && url.pathname.endsWith("/git-upload-pack")) return await forward(request, response, `https://github.com${url.pathname}`, await read(request));
    if (get && !url.pathname.startsWith("/api/") && (!url.pathname.endsWith("/info/refs") || url.searchParams.get("service") === "git-upload-pack")) return await forward(request, response, `https://github.com${url.pathname}${url.search}`);
    console.log(`Refused ${request.method} ${url.pathname}: this run has no credential that can write to GitHub`);
    json(response, { message: "This run has no credential that can write to GitHub" }, 403);
  } catch (error) {
    console.log(`Failed ${request.method} ${url.pathname}: ${error.message}`);
    if (!response.headersSent) json(response, { message: error.message }, 502);
    else response.destroy();
  }
});
// Container actions reach it from their own network in the machine.
server.listen(Number(new URL(address).port), "0.0.0.0");
'''
