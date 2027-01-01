import init, { schedule } from "./browser_build.js";
import { Compute, workerFetch } from "./compute.mjs";
import { digestOf } from "./reapi.mjs";

const native = document.documentElement.hasAttribute("data-native");
const remote = native || document.documentElement.hasAttribute("data-remote");
const session = native && await fetch("/session").then(r => r.ok && r.json());
const headers = session ? { "x-csrf-token": session.csrf, "x-project": session.project } : {};
const compute = new Compute(remote ? { headers, url: new URL(`./executor/${crypto.randomUUID()}`, location.href).href }
  : { url: "https://worker.invalid", fetch: workerFetch(new Worker(new URL("./worker.mjs", import.meta.url), { type: "module" })) });
const $ = selector => document.querySelector(selector);
const fields = [...document.querySelectorAll(".inputs textarea")];
const manifest = $("#manifest");
let cards = [];
const button = $("button");
const status = $("output");
$("#host").textContent = remote ? "Executor: orb server" : "Executor: local Web Worker";
$("#note").textContent = remote ? "Lists go to the demo server. Use sample data only." : "Files stay in this browser.";

let evaluationBytes = 0;
function loadPlan(signal) {
  const worker = new Worker(new URL("./planner.mjs", import.meta.url), { type: "module" });
  let timeout;
  return new Promise((resolve, reject) => {
    signal.addEventListener("abort", () => reject(signal.reason), { once: true });
    timeout = setTimeout(() => reject(Error("Starlark exceeded the demo time limit")), 5000);
    worker.onerror = event => reject(Error(event.message));
    worker.onmessage = ({ data }) => {
      if (data.error) return reject(data.error);
      evaluationBytes = data.memory;
      resolve(data.plan);
    };
    worker.postMessage({ module, source: manifest.value, paths: sources, native,
      modules: { "rules/build.star": $("#rules").value }, platform: { os: "linux" } });
  }).finally(() => { clearTimeout(timeout); worker.terminate(); });
}
const sources = native ? ["src/example.c", "src/linenoise.c", "src/linenoise.h"] : ["data/north.txt", "data/south.txt"];
const download = $("#download");
if (native) {
  const account = $("#account");
  account.hidden = false;
  if (session) {
    account.textContent = `Sign out · ${session.project}`;
    account.onclick = async event => {
      event.preventDefault();
      active?.abort();
      const response = await fetch("/logout", { method: "POST", headers });
      if (response.ok || response.status === 401) location.reload();
      else status.textContent = "Sign-out failed";
    };
  }
  $("#host").textContent = "Executor: NativeLink · Linux";
  $("h1").textContent = "Build Linenoise 1.0";
  $("p").textContent = "Wasm shares the CLI’s fixed-graph scheduling loop. JavaScript hashes inputs and queries NativeLink’s cache.";
  $("#note").textContent = "Local worker only. Cancellation stops the tab, not necessarily the process.";
  const { default: fixture } = await import("./fixture.mjs");
  const extra = fields[0].parentElement.cloneNode(true);
  $(".inputs").append(extra);
  fields.push(extra.querySelector("textarea"));
  fields.forEach((field, i) => {
    field.parentElement.firstChild.textContent = sources[i];
    field.maxLength = 45000;
    field.value = fixture[sources[i]];
  });
  manifest.value = fixture["struo.star"];
  $("#rules").value = fixture["rules/build.star"];
  button.textContent = "Build program";
}
function state(index, value) {
  cards[index].dataset.state = value;
  cards[index].lastElementChild.textContent = value;
}

let active;
let builds = 0;
async function build() {
  if (active) return active.abort();
  active = new AbortController();
  const { signal } = active;
  const files = new Map(sources.map((name, i) => [name, new Blob([fields[i].value])]));
  if (!download.hidden) URL.revokeObjectURL(download.href);
  download.hidden = true;
  const outputs = [];
  let hits = 0;
  button.textContent = "Cancel";
  [...fields, manifest, $("#rules")].forEach(field => field.readOnly = true);
  cards = [];
  $("#graph").textContent = "Evaluating struo.star…";
  $("label[for=result]").textContent = "Last declared target";
  $("#result").textContent = "Building…";
  status.textContent = `Build ${++builds} in progress`;
  try {
    const plan = await loadPlan(signal);
    if (native && location.search === "?slow") {
      plan[0].argv.unshift("/usr/bin/python3", "-c", "import time,os,sys; time.sleep(12); os.execv(sys.argv[1],sys.argv[1:])");
      plan[0].cachePolicy = "off";
    }
    const edges = plan.map(node => [node.name, Object.values(node.inputs).filter(Number.isInteger).map(i => plan[i].name)]);
    cards = plan.map(node => {
      const card = document.createElement("article");
      const title = document.createElement("span");
      title.textContent = node.name;
      const inputs = document.createElement("small");
      inputs.textContent = Object.values(node.inputs).map(ref => Number.isInteger(ref) ? plan[ref].file : ref).join(", ");
      title.append(inputs);
      card.append(title, document.createElement("small"));
      return card;
    });
    $("#graph").replaceChildren(...cards);
    $("label[for=result]").textContent = plan.at(-1).file.split("/").at(-1);
    cards.forEach((_, i) => state(i, "Waiting"));
    await schedule(JSON.stringify(edges), async index => {
      signal.throwIfAborted();
      const node = plan[index];
      state(index, "Running");
      const inputs = Object.fromEntries(await Promise.all(Object.entries(node.inputs).map(async ([path, ref]) =>
        [path, Number.isInteger(ref) ? outputs[ref] : new Uint8Array(await files.get(ref).arrayBuffer())])));
      const { cached, result } = await compute.run({ argv: node.argv, inputs, outputs: [node.output],
        timeoutMs: 30000, env: node.env, cachePolicy: node.cachePolicy,
      }, { signal });
      signal.throwIfAborted();
      if (result.exitCode !== 0) {
        state(index, "Failed");
        if (result.stderr) $("#result").textContent = new TextDecoder().decode(await compute.getBlob(result.stderr, { signal }));
        return result.exitCode;
      }
      outputs[index] = result.outputs[node.output];
      if (!outputs[index]) throw new Error(`Missing ${node.output}`);
      if (cached) hits++;
      state(index, cached ? "Cached" : "Ran");
      return 0;
    });
    const digest = outputs.at(-1);
    const bytes = await compute.getBlob(digest, { signal });
    if (bytes.length !== digest.sizeBytes || (await digestOf(bytes)).hash !== digest.hash) throw new Error("Output digest mismatch");
    signal.throwIfAborted();
    if (native) {
      if (new DataView(bytes.buffer, bytes.byteOffset).getUint32(0) !== 0x7f454c46) throw new Error("Expected an ELF executable");
      $("#result").textContent = `ELF executable\n${bytes.length} bytes\n\nSHA-256\n${digest.hash}`;
      download.href = URL.createObjectURL(new Blob([bytes]));
      download.download = plan.at(-1).file.split("/").at(-1);
      download.hidden = false;
    } else $("#result").textContent = new TextDecoder().decode(bytes) || "(empty file)";
    status.textContent = `Build ${builds} · ${plan.length - hits} ran · ${hits} cached`;
  } catch (error) {
    const cancelled = signal.aborted;
    active.abort();
    if (!cards.length) $("#graph").textContent = "No actions scheduled";
    status.textContent = cancelled ? "Cancelled" : String(error);
    if (cancelled || $("#result").textContent === "Building…") $("#result").textContent = "No output";
    cards.forEach((card, i) => {
      if (card.dataset.state === "Running") state(i, cancelled ? "Cancelled" : "Failed");
      if (card.dataset.state === "Waiting") state(i, "Skipped");
    });
  } finally {
    active = null;
    [...fields, manifest, $("#rules")].forEach(field => field.readOnly = false);
    button.textContent = "Rebuild";
    measure();
  }
}
const module = await WebAssembly.compileStreaming(fetch(new URL("./browser_build_bg.wasm", import.meta.url)))
  .catch(error => { status.textContent = String(error); throw error; });
const wasm = await init({ module_or_path: module });
function measure() {
  $("#memory").textContent = `Wasm: ${wasm.memory.buffer.byteLength / 1024} KiB in tab` +
    (evaluationBytes ? ` · ${evaluationBytes / 1024} KiB in last evaluation worker` : "");
}
measure();
button.onclick = build;
button.disabled = native && !session;
status.textContent = button.disabled ? "Sign in with the test account to build" : "Ready to build";
