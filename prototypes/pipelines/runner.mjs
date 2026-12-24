// Runs one operation in a job's session and writes what happened. It knows
// containers, processes and files; everything about GitHub Actions beyond
// the command files' names stays in Starlark.
import { spawnSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const WORK = "/home/runner/work";
const ROOT = "/home/user/pipelines";
const HUB = "http://struo.ghe.com:7788";
// Where a virtual machine keeps job files on its own disk.
const LOCAL = "/data/jobs";
// Untrusted workflows may post results to these without a credential.
const BLOCKED = ["coveralls.io", "codecov.io", "api.codecov.io", "ingest.codecov.io", "uploader.codecov.io", "cli.codecov.io", "upload.pypi.org", "test.pypi.org", "uploads.github.com"];
const FILES = ["output", "env", "path", "state", "summary"];

// With this file, jobs run on a virtual machine: it holds the address of the
// Docker daemon there. The job container is then only the machine's image. It
// is privileged and holds the daemon's socket, and the virtual machine isolates.
const machine = fs.existsSync(path.join(ROOT, "machine")) ? fs.readFileSync(path.join(ROOT, "machine"), "utf8").trim() : "";
const client = ["-n", "docker", ...(machine ? ["-H", machine] : [])];

const docker = (args, options = {}) =>
  spawnSync("sudo", [...client, ...args], { encoding: "utf8", maxBuffer: 1 << 28, ...options });

if (process.argv[2] === "--conclude") {
  const [, , , out, ...results] = process.argv;
  const jobs = results.map((file) => ({ job: path.basename(path.dirname(file)), ...JSON.parse(fs.readFileSync(file)) }));
  fs.writeFileSync(out, JSON.stringify(jobs, null, 2));
  for (const job of jobs) console.log(`${job.result.padEnd(11)} ${job.job}${job.reason ? `  (${job.reason})` : ""}`);
  process.exit(jobs.some((job) => ["failure", "unsupported"].includes(job.result)) ? 1 : 0);
}

const spec = JSON.parse(fs.readFileSync(process.argv[2]));
const session = `struo-${spec.session}`;
const IMAGE = `struo-pipelines-ubuntu:${spec.release}`;
const home = path.join(ROOT, "sessions", spec.session);
const host = (inside) => path.join(home, "work", path.relative(WORK, inside));
const started = Date.now();
const log = path.join(ROOT, "logs", spec.run_id, `${path.basename(path.dirname(process.argv[3]))}.log`);
fs.mkdirSync(path.dirname(log), { recursive: true });

function finish(result) {
  const record = { exit: 0, ...result, ms: Date.now() - started };
  fs.writeFileSync(process.argv[3], JSON.stringify(record));
  fs.appendFileSync(path.join(ROOT, "logs", spec.run_id, "steps.jsonl"), JSON.stringify({ step: path.basename(log, ".log"), op: spec.op, name: spec.name, exit: record.exit, ms: record.ms, cached: record.cached, started }) + "\n");
}

function runtimeToken() {
  const part = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
  return `${part({ alg: "none" })}.${part({ scp: `Actions.Results:${spec.run_id}:${spec.session}`, ac: JSON.stringify([{ Scope: spec.env?.GITHUB_REF ?? "", Permission: 3 }]), nbf: 0, exp: 4102444800 })}.none`;
}

// Output goes to the log as it comes; only annotations are kept in memory.
function run(args, timeoutMinutes) {
  return new Promise((resolve) => {
    const out = fs.createWriteStream(log, { flags: "a" });
    out.write(`# ${spec.name}\n`);
    const child = spawn("sudo", [...client, ...args]);
    const annotations = [];
    const keep = (chunk) => {
      out.write(chunk);
      for (const line of chunk.toString().split("\n")) if (/^::(error|warning)/.test(line) && annotations.length < 20) annotations.push(line.slice(0, 500));
    };
    child.stdout.on("data", keep);
    child.stderr.on("data", keep);
    let timedOut = false;
    const minutes = Number(timeoutMinutes) || 360;
    const timer = setTimeout(() => {
      timedOut = true;
      docker(["kill", session]);
    }, minutes * 60000);
    child.on("close", (code) => {
      clearTimeout(timer);
      out.end(`# exit ${code}\n`, () => resolve({ exit: timedOut ? 124 : code ?? 1, annotations }));
    });
  });
}

// Fresh command files for a step, on both sides of the mount.
function commandFiles() {
  const id = path.basename(log, ".log");
  const env = {};
  for (const name of FILES) {
    const inside = `${WORK}/_temp/_runner_file_commands/${name}_${id}`;
    fs.mkdirSync(path.dirname(host(inside)), { recursive: true });
    fs.writeFileSync(host(inside), "");
    env[{ output: "GITHUB_OUTPUT", env: "GITHUB_ENV", path: "GITHUB_PATH", state: "GITHUB_STATE", summary: "GITHUB_STEP_SUMMARY" }[name]] = inside;
  }
  const read = () => Object.fromEntries(FILES.map((name) => [name, fs.readFileSync(host(`${WORK}/_temp/_runner_file_commands/${name}_${id}`), "utf8")]));
  return { env, read };
}

const user = () => fs.readFileSync(path.join(home, "user"), "utf8");

function environment(files) {
  const base = {
    HOME: user() === "0" ? "/root" : "/home/runner",
    RUNNER_OS: "Linux", RUNNER_ARCH: "X64", RUNNER_NAME: "struo", RUNNER_ENVIRONMENT: "self-hosted",
    RUNNER_TEMP: `${WORK}/_temp`, RUNNER_TOOL_CACHE: spec.tools, AGENT_TOOLSDIRECTORY: spec.tools, RUNNER_WORKSPACE: path.dirname(spec.workspace),
    ACTIONS_RUNTIME_TOKEN: runtimeToken(), ACTIONS_RESULTS_URL: `${HUB}/`, ACTIONS_CACHE_SERVICE_V2: "true",
    ImageOS: `ubuntu${spec.release.split(".")[0]}`,
    // The hub decides whether to answer; the job never holds the real request token.
    ...(spec.identity ? { ACTIONS_ID_TOKEN_REQUEST_URL: `${HUB}/identity-token?job=${spec.session}`, ACTIONS_ID_TOKEN_REQUEST_TOKEN: runtimeToken() } : {}),
    ...spec.env, ...files.env,
  };
  const imagePath = fs.readFileSync(path.join(home, "path"), "utf8");
  base.PATH = [...(spec.path || []), base.PATH || imagePath].join(":");
  return Object.entries(base).flatMap(([name, value]) => ["-e", `${name}=${value}`]);
}

function shell(name, script) {
  const known = {
    bash: ["bash", "--noprofile", "--norc", "-e", "-o", "pipefail", script],
    sh: ["sh", "-e", script],
    python: ["python3", script],
    pwsh: ["pwsh", "-command", `. '${script}'`],
  };
  if (!name) return ["bash", "-e", script];
  return known[name] || name.split(" ").filter(Boolean).map((part) => part.replace("{0}", script));
}

// A job holds its machine from its first step to its last, but Struo admits
// one action at a time. So whole jobs are admitted here.
const SLOTS = 1;
const slots = path.join(ROOT, "slots");
async function acquire() {
  fs.mkdirSync(slots, { recursive: true });
  for (;;) {
    for (let index = 0; index < SLOTS; index++) {
      try {
        fs.writeFileSync(path.join(slots, String(index)), session, { flag: "wx" });
        return;
      } catch {}
    }
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}
function release() {
  for (const name of fs.readdirSync(slots)) if (fs.readFileSync(path.join(slots, name), "utf8") === session) fs.rmSync(path.join(slots, name));
}

const operations = {
  async start() {
    await acquire();
    fs.mkdirSync(host(spec.workspace), { recursive: true });
    fs.mkdirSync(host(`${WORK}/_temp/_github_workflow`), { recursive: true });
    fs.mkdirSync(host(`${WORK}/_actions`), { recursive: true });
    fs.writeFileSync(host(`${WORK}/_temp/_github_workflow/event.json`), JSON.stringify(spec.event, null, 2));
    fs.mkdirSync(path.join(home, "user-home"), { recursive: true });
    docker(["rm", "-f", session]);
    const container = spec.container || {};
    const image = container.image || IMAGE;
    const env = Object.entries(container.env || {}).flatMap(([name, value]) => ["-e", `${name}=${value}`]);
    const names = Object.keys(spec.services).flatMap((name) => ["--add-host", `${name}:127.0.0.1`]);
    // Only the files both sides exchange are shared with a virtual machine; the
    // rest stays on its own disk.
    const shared = ["_runner_file_commands", "_github_workflow"].map((name) => `${WORK}/_temp/${name}`);
    for (const inside of shared) fs.mkdirSync(host(inside), { recursive: true });
    const isolation = !machine ? ["--memory", "6g", "--cpus", "8", "--pids-limit", "8192"] : [
      "--privileged", "--network", "host", "-v", "/var/run/docker.sock:/var/run/docker.sock", "-v", "/sys/kernel/security:/sys/kernel/security",
      ...[["home", "/home/runner"], ["space", path.dirname(spec.workspace)], ["temp", `${WORK}/_temp`], ["tool", `${WORK}/_tool`], ["tmp", "/tmp"]].flatMap(([name, inside]) => ["-v", `${LOCAL}/${spec.session}/${name}:${inside}`]),
      ...shared.flatMap((inside) => ["-v", `${host(inside)}:${inside}`])];
    // The open file limit GitHub sets on its own machines; Docker's default is far lower.
    const created = docker(["run", "-d", "--name", session, "--ulimit", "nofile=65536:65536", "--label", "struo-session", "--add-host", "struo.ghe.com:172.17.0.1", ...BLOCKED.flatMap((name) => ["--add-host", `${name}:127.0.0.1`]), ...names, ...isolation, ...(container.image || machine ? [] : ["-v", `${home}/user-home:/home/runner`]), "-v", `${home}/work:${WORK}`, "-v", `${ROOT}/node:/opt/struo-node:ro`, ...env, "-w", spec.workspace, "--entrypoint", "tail", image, "-f", "/dev/null"]);
    fs.appendFileSync(log, created.stdout + created.stderr);
    if (created.status !== 0) return finish({ exit: 1, services: {} });
    // Jobs mount overlays in /tmp, which needs a real disk and not the image's own overlay.
    if (machine) docker(["exec", session, "chmod", "1777", "/tmp"]);
    // Hosted runners use an unprivileged user with sudo, and tests rely on it.
    // The user has the same id as this process, which writes the shared files.
    if (!container.image) docker(["exec", session, "sh", "-c", `usermod -l runner -d /home/runner ubuntu && mkdir -p /home/runner && chown 1000:1000 /home/runner /home/runner/work /home/runner/work/*/ && mkdir -p ${spec.workspace} && chown 1000:1000 ${spec.workspace} && echo 'runner ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/runner && chmod -R a+rwX /opt/hostedtoolcache /usr/local/bin${machine ? " && chmod a+rw /var/run/docker.sock" : ""}`]);
    fs.writeFileSync(path.join(home, "user"), container.image ? "0" : "1000");
    fs.writeFileSync(path.join(home, "path"), docker(["exec", session, "sh", "-c", "printf %s \"$PATH\""]).stdout);
    const services = {};
    let exit = 0;
    // Services share the job's network, so their ports are on localhost.
    for (const [name, service] of Object.entries(spec.services)) {
      const id = `${session}-${name}`;
      docker(["rm", "-f", id]);
      const options = (String(service.options || "").match(/(?:[^\s"']+|"[^"]*"|'[^']*')+/g) || []).map((option) => option.replace(/["']/g, ""));
      const allowed = options.join(" ").match(/--(?!health)[a-z-]+/g) || [];
      if (allowed.length) fs.appendFileSync(log, `service ${name}: ignored ${allowed.join(" ")}\n`);
      const health = options.filter((option, index) => option.startsWith("--health") || (options[index - 1] || "").startsWith("--health"));
      const made = docker(["run", "-d", "--name", id, "--label", "struo-session", "--network", `container:${session}`, ...health, ...Object.entries(service.env || {}).flatMap(([key, value]) => ["-e", `${key}=${value}`]), service.image]);
      fs.appendFileSync(log, made.stdout + made.stderr);
      if (made.status !== 0) exit = 1;
      for (let attempt = 0; attempt < 60 && made.status === 0; attempt++) {
        const state = docker(["inspect", "-f", "{{if .State.Health}}{{.State.Health.Status}}{{else}}healthy{{end}}", id]).stdout.trim();
        if (state === "healthy") break;
        if (attempt === 59) exit = 1;
        await new Promise((resolve) => setTimeout(resolve, 1000));
      }
      services[name] = { id, ports: Object.fromEntries((service.ports || []).map((port) => { const inner = String(port).split(":").pop().split("/")[0]; return [inner, inner]; })) };
    }
    finish({ exit, services });
  },

  async actions() {
    const actions = {};
    let cached = 0;
    await Promise.all(spec.references.map(async (reference) => {
      try {
        const [name, ref] = reference.split("@");
        const [owner, repo, ...directory] = name.split("/");
        // A tag moves, so it is resolved in every run. The commit it names
        // does not, so the source is fetched once.
        let commit = ref;
        if (!/^[0-9a-f]{40}$/.test(ref)) {
          const remote = spawnSync("git", ["-c", "credential.helper=", "ls-remote", `https://github.com/${owner}/${repo}`, `refs/tags/${ref}^{}`, `refs/tags/${ref}`, `refs/heads/${ref}`], { encoding: "utf8", env: { PATH: process.env.PATH, HOME: "/nonexistent", GIT_TERMINAL_PROMPT: "0" } });
          const lines = remote.stdout.trim().split("\n").filter(Boolean).map((line) => line.split("\t"));
          commit = (lines.find(([, found]) => found.endsWith("^{}")) || lines[0] || [])[0];
          if (!commit) throw new Error(`no ref ${ref} in ${owner}/${repo}`);
        }
        const store = path.join(ROOT, "actions", owner, repo, commit);
        if (fs.existsSync(path.join(store, ".complete"))) cached++;
        else {
          fs.mkdirSync(path.dirname(store), { recursive: true });
          const staging = fs.mkdtempSync(`${store}-`);
          const response = await fetch(`https://codeload.github.com/${owner}/${repo}/tar.gz/${commit}`);
          if (!response.ok) throw new Error(`HTTP ${response.status} for ${owner}/${repo}@${commit}`);
          const unpacked = spawnSync("tar", ["-xz", "--strip-components=1", "--no-same-owner", "-C", staging], { input: Buffer.from(await response.arrayBuffer()) });
          if (unpacked.status !== 0) throw new Error(`could not unpack ${reference}`);
          fs.writeFileSync(path.join(staging, ".complete"), "");
          // Jobs start together, so another one may have finished first.
          try {
            fs.renameSync(staging, store);
          } catch (error) {
            if (!fs.existsSync(path.join(store, ".complete"))) throw error;
            fs.rmSync(staging, { recursive: true });
          }
        }
        const inside = `${WORK}/_actions/${owner}/${repo}/${ref.replaceAll("/", "-")}`;
        fs.cpSync(store, host(inside), { recursive: true, verbatimSymlinks: true });
        const found = ["action.yml", "action.yaml", "Dockerfile"].map((file) => path.join(store, ...directory, file)).find((file) => fs.existsSync(file));
        if (!found) throw new Error(`no action.yml in ${name}`);
        const metadata = found.endsWith("Dockerfile") ? "runs: {using: docker, image: Dockerfile}" : fs.readFileSync(found, "utf8");
        actions[reference] = { path: [inside, ...directory].join("/"), metadata, repository: `${owner}/${repo}`, ref, commit };
      } catch (error) {
        actions[reference] = { error: error.message };
      }
    }));
    finish({ actions, cached: `${cached}/${spec.references.length}` });
  },

  async hash() {
    if (machine) throw new Error("hashFiles is not available on a virtual machine yet");
    const hashes = {};
    for (const key of spec.patterns) {
      const root = host(spec.workspace);
      const patterns = JSON.parse(key);
      const files = new Set();
      for (const pattern of patterns) {
        const exclude = pattern.startsWith("!");
        for (const file of fs.globSync(exclude ? pattern.slice(1) : pattern, { cwd: root })) exclude ? files.delete(file) : files.add(file);
      }
      const digest = createHash("sha256");
      let count = 0;
      for (const file of [...files].sort()) {
        const full = path.join(root, file);
        if (!fs.lstatSync(full).isFile()) continue;
        digest.update(createHash("sha256").update(fs.readFileSync(full)).digest());
        count++;
      }
      hashes[key] = count ? digest.digest("hex") : "";
    }
    finish({ hashes });
  },

  async run() {
    const files = commandFiles();
    const script = `${WORK}/_temp/_runner_file_commands/${path.basename(log, ".log")}.sh`;
    fs.writeFileSync(host(script), spec.script);
    const directory = spec.directory ? path.resolve(spec.workspace, spec.directory) : spec.workspace;
    const result = await run(["exec", "-u", user(), "-w", directory, ...environment(files), session, ...shell(spec.shell, script)], spec.timeout);
    finish({ ...result, files: files.read() });
  },

  async node() {
    const files = commandFiles();
    // Actions run on the machine's own Node.js, never the one a step installed.
    const result = await run(["exec", "-u", user(), "-w", spec.workspace, ...environment(files), session, "/opt/struo-node/bin/node", spec.script], spec.timeout);
    finish({ ...result, files: files.read() });
  },

  async docker() {
    if (machine) throw new Error("container actions are not available on a virtual machine yet");
    const files = commandFiles();
    let image = spec.image;
    if (spec.build) {
      image = `${session}-${path.basename(log, ".log")}`.toLowerCase().replaceAll(".", "-");
      const built = await run(["build", "-t", image, "-f", path.join(host(spec.build), spec.dockerfile), host(spec.build)]);
      if (built.exit !== 0) return finish({ ...built, files: files.read() });
    }
    // Container actions see the workspace under GitHub's fixed paths.
    const remap = (value) => value.replaceAll(spec.workspace, "/github/workspace").replaceAll(`${WORK}/_temp/_github_workflow`, "/github/workflow").replaceAll(`${WORK}/_temp/_runner_file_commands`, "/github/file_commands");
    const env = environment(files).map(remap).filter((value, index, all) => !/^(PATH|HOME)=/.test(value) && !(value === "-e" && /^(PATH|HOME)=/.test(all[index + 1])));
    const entrypoint = spec.entrypoint ? ["--entrypoint", spec.entrypoint] : [];
    const words = spec.arguments || (spec.args ? spec.args.match(/(?:[^\s"']+|"[^"]*"|'[^']*')+/g).map((word) => word.replace(/^["']|["']$/g, "")) : []);
    const result = await run(["run", "--rm", "--label", "struo-session", "--network", `container:${session}`, "--memory", "6g", "-v", `${host(spec.workspace)}:/github/workspace`, "-v", `${host(`${WORK}/_temp/_github_workflow`)}:/github/workflow`, "-v", `${host(`${WORK}/_temp/_runner_file_commands`)}:/github/file_commands`, "-w", "/github/workspace", ...env, "-e", "HOME=/github/home", ...entrypoint, image, ...words.map(remap)], spec.timeout);
    if (spec.build) docker(["rmi", "-f", image]);
    finish({ ...result, files: files.read() });
  },

  async end() {
    const listed = docker(["ps", "-aq", "--filter", `name=^${session}(-|$)`]).stdout.trim().split("\n").filter(Boolean);
    if (listed.length) docker(["rm", "-f", "-v", ...listed]);
    if (machine) docker(["run", "--rm", "-v", `${LOCAL}:/jobs`, "--entrypoint", "rm", IMAGE, "-rf", `/jobs/${spec.session}`]);
    spawnSync("sudo", ["-n", "rm", "-rf", home]);
    release();
    finish({});
  },
};

try {
  await operations[spec.op]();
} catch (error) {
  fs.appendFileSync(log, `${error.stack}\n`);
  finish({ exit: 1, files: Object.fromEntries(FILES.map((name) => [name, ""])), hashes: {}, actions: {}, services: {} });
}
