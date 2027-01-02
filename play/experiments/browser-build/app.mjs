import init, { expand, schedule } from "./browser_build.js";
import { Compute, workerFetch } from "./compute.mjs";
import { digestOf } from "./reapi.mjs";

const pinned = document.documentElement.hasAttribute("data-pinned");
const device = document.documentElement.hasAttribute("data-device");
const native = pinned || document.documentElement.hasAttribute("data-native");
const remote = native || document.documentElement.hasAttribute("data-remote");
const library = native && location.search === "?library" && await fetch("./library.json").then(r => r.json());
const info = native && !pinned && await fetch("/session").then(r => (r.ok || device && r.status === 401) && r.json());
const session = info?.csrf && info;
const headers = session ? { "x-csrf-token": session.csrf, "x-project": session.project } : {};
const compute = new Compute(remote ? { headers, url: new URL(`./executor/${crypto.randomUUID()}`, location.href).href }
  : { url: "https://worker.invalid", fetch: workerFetch(new Worker(new URL("./worker.mjs", import.meta.url), { type: "module" })) });
const $ = selector => document.querySelector(selector);
const fields = [...document.querySelectorAll(".inputs textarea")];
const manifest = $("#manifest");
let cards = [];
const button = $("button");
const status = $("output");
if (remote) $("#host").textContent = "Executor: orb server";
$("#note").textContent = remote ? "Lists go to the demo server. Use sample data only." : "Files stay in this browser.";

const discover = !native && location.search === "?discover";
if (discover) {
  $("h1").textContent = "Discover work during a build";
  $("p").textContent = "The worker reports which lists contain items. Starlark adds a sort for each, and a merge only when both have items. Clear a list and rebuild.";
  manifest.value = `genrule(name = "scan", srcs = glob(["data/*.txt"]), cmd = "scan $(SRCS) > $@", outs = ["scan.json"])`;
  $("#editor details").hidden = true;
}
const channel = !remote && window !== window.top;
const catalog = !remote && !discover && !channel;
if (remote || discover) {
  $(".controls").before($("#editor"));
  $("#editor").open = !channel;
  $("label[for=result]").textContent = "Last declared target";
}
if (channel) {
  document.documentElement.classList.add("channel");
  $("#editor summary").textContent = "Edit Starlark";
  if (!discover) {
    $("h1").textContent = "Browser builds";
    $("p").textContent = "Build twice, then edit one list. Which actions run again?";
  }
}
if (catalog) {
  $("#editor").append($("#memory"));
  $("#graph").textContent = "Reading the build rules…";
  $("#result").textContent = "Press Build list to see the result.";
  for (const field of [...fields, manifest, $("#rules")]) {
    field.oninput = () => {
      if (button.disabled) return;
      status.textContent = builds ? "Changed since the last build. Rebuild to update the result." : "Ready to build";
      if (field === manifest || field === $("#rules")) $("#graph").textContent = "Build to load the edited rules.";
    };
  }
}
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
      modules: library || discover ? {} : { "rules/build.star": $("#rules").value }, platform: library.machine ?? { os: "linux" } });
  }).finally(() => { clearTimeout(timeout); worker.terminate(); });
}
const sources = library ? ["src/answer.c", "config.h.in"] : native ? ["src/example.c", "src/linenoise.c", "src/linenoise.h"] : ["data/north.txt", "data/south.txt"];
const download = $("#download");
async function signIn(event) {
  event.preventDefault();
  const account = event.currentTarget;
  account.hidden = true;
  status.textContent = "Requesting a code…";
  const post = path => fetch(`/device/${path}`, { method: "POST", signal: AbortSignal.timeout(15000) });
  let cancelled = false;
  try {
    const start = await post("start");
    if (!start.ok) throw Error();
    const { code, url, delay } = await start.json();
    const link = document.createElement("a");
    link.href = url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.textContent = "Open Tuist";
    status.replaceChildren(link, ` and enter ${code}. Approve only this request.`);
    account.textContent = "Cancel sign-in";
    account.hidden = false;
    account.onclick = async e => {
      e.preventDefault();
      cancelled = true;
      try { await post("cancel"); } finally { location.reload(); }
    };
    while (!cancelled) {
      await new Promise(resolve => setTimeout(resolve, delay));
      if (cancelled) return;
      const poll = await post("poll");
      if (poll.status === 202) continue;
      if (poll.status === 204) return location.reload();
      if (poll.status === 403) throw Error("Check project write access and remote execution.");
      if (poll.status === 410) throw Error("Code expired or already used.");
      throw Error();
    }
  } catch (error) {
    status.textContent = error.message || "Could not sign in. Try again.";
    account.hidden = false;
    account.textContent = "Retry sign-in";
    account.onclick = signIn;
  }
}
if (native) {
  const account = $("#account");
  account.hidden = pinned;
  if (session) {
    account.textContent = device ? "Sign out" : `Sign out · ${session.project}`;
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
  const fixture = library.files ?? (await import("./fixture.mjs")).default;
  if (!library) {
    const extra = fields[0].parentElement.cloneNode(true);
    $(".inputs").append(extra);
    fields.push(extra.querySelector("textarea"));
  }
  fields.forEach((field, i) => {
    field.parentElement.firstChild.textContent = sources[i];
    field.maxLength = 45000;
    field.value = fixture[sources[i]];
  });
  manifest.value = fixture["struo.star"];
  $("#rules").value = fixture["rules/build.star"];
  if (pinned) {
    $("#host").textContent = "Executor: restricted Linux worker";
    $("p").textContent = "Your tab runs Starlark and schedules two compiles, a link and a strip. Rebuild to see cache hits.";
    $("#note").textContent = "Fixed Linenoise sources and commands. No sign-in required.";
    fields.forEach(field => field.readOnly = true);
  }
  button.textContent = "Build program";
  if (library) {
    $("#editor details").hidden = true;
    $("h1").textContent = "Build a C library";
    $("p").textContent = "Struo’s c_library rule compiles against a generated header, then archives the object with the worker’s toolchain.";
    $("#note").textContent = library.machine.probes['["/usr/bin/cc","--version"]'].split("\n")[0];
    button.textContent = "Build library";
    download.textContent = "Download archive";
  }
  if (pinned) {
    const link = document.createElement("a");
    link.href = library ? "./" : "?library";
    link.textContent = library ? "Try Linenoise" : "Try c_library";
    $("header").append(link);
  }
  if (device) {
    $("#host").textContent = `Tuist · ${info.project}`;
    $("p").textContent = "Your tab plans the build. Tuist runs the commands on Linux. Review the files and commands before building.";
    $("#note").textContent = "Device sign-in gives the local gateway your Tuist permissions for up to 10 minutes. Sign out when done.";
    if (!session) {
      account.textContent = "Sign in with Tuist";
      account.href = "#signin";
      account.onclick = signIn;
    }
  }
}
function state(index, value) {
  cards[index].dataset.state = value;
  cards[index].lastElementChild.textContent = value;
}

function showSteps(plan, initial) {
  for (const node of plan) {
    const card = document.createElement("article");
    const title = document.createElement("span");
    const inputs = Object.values(node.inputs).map(ref => Number.isInteger(ref) ? plan[ref].file : ref);
    if (catalog) {
      const labels = { sort: `Sort ${inputs[0].split("/").pop()}`, merge: "Merge sorted lists", unique: "Remove duplicates" };
      title.textContent = labels[node.argv[0]] ?? node.name;
      card.title = `${node.name}: ${inputs.join(", ")} → ${node.file}`;
    } else {
      title.textContent = node.name;
      const paths = document.createElement("small");
      paths.textContent = inputs.join(", ");
      title.append(paths);
    }
    card.append(title, document.createElement("small"));
    cards.push(card);
    state(cards.length - 1, initial);
  }
  $("#graph").replaceChildren(...cards);
  $("label[for=result]").textContent = plan.at(-1).file.split("/").at(-1);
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
  let hits = 0;
  button.textContent = "Cancel";
  [...fields, manifest, $("#rules")].forEach(field => field.readOnly = true);
  cards = [];
  $("#graph").textContent = "Evaluating struo.star…";
  $("label[for=result]").textContent = "Last declared target";
  $("#result").textContent = "Building…";
  status.textContent = `Build ${++builds} in progress`;
  async function runBatch(plan) {
    const outputs = [];
    const offset = cards.length;
    const edges = plan.map(node => [node.name, Object.values(node.inputs).filter(Number.isInteger).map(i => plan[i].name)]);
    showSteps(plan, "Waiting");
    await schedule(JSON.stringify(edges), async index => {
      signal.throwIfAborted();
      const node = plan[index];
      state(offset + index, "Running");
      const inputs = Object.fromEntries(await Promise.all(Object.entries(node.inputs).map(async ([path, ref]) =>
        [path, Number.isInteger(ref) ? outputs[ref] : new Uint8Array(await files.get(ref).arrayBuffer())])));
      const { cached, result } = await compute.run({ argv: node.argv, inputs, outputs: [node.output],
        timeoutMs: 30000, env: node.env, cachePolicy: node.cachePolicy,
      }, { signal });
      signal.throwIfAborted();
      if (result.exitCode !== 0) {
        state(offset + index, "Failed");
        if (result.stderr) $("#result").textContent = new TextDecoder().decode(await compute.getBlob(result.stderr, { signal }));
        return result.exitCode;
      }
      outputs[index] = result.outputs[node.output];
      if (!outputs[index]) throw new Error(`Missing ${node.output}`);
      if (cached) hits++;
      state(offset + index, cached ? "Cached" : "Ran");
      return 0;
    });
    const digest = outputs.at(-1);
    if (plan.at(-1).argv[0] === "scan" && digest.sizeBytes > 128) throw Error("Scan exceeded 128 bytes");
    const bytes = await compute.getBlob(digest, { signal });
    if (bytes.length !== digest.sizeBytes || (await digestOf(bytes)).hash !== digest.hash) throw new Error("Output digest mismatch");
    signal.throwIfAborted();
    return { digest, bytes };
  }
  try {
    const plan = await loadPlan(signal);
    if (native && !pinned && location.search === "?slow") {
      plan[0].argv.unshift("/usr/bin/python3", "-c", "import time,os,sys; time.sleep(12); os.execv(sys.argv[1],sys.argv[1:])");
      plan[0].cachePolicy = "off";
    }
    let { digest, bytes } = await runBatch(plan);
    if (plan.at(-1).argv[0] === "scan") {
      const children = JSON.parse(expand(digest.hash, new TextDecoder("utf-8", { fatal: true }).decode(bytes)));
      const refs = new Map(children.map((node, i) => [node.outputs[0], i]));
      ({ digest, bytes } = await runBatch(children.map(({ name, argv, inputs, outputs: [file] }) => ({
        name, argv, file, output: argv[0] === "sort" ? "sorted" : file,
        inputs: Object.fromEntries(Object.entries(inputs).map(([slot, ref]) => [slot, refs.get(ref) ?? ref])),
      }))));
    }
    if (native) {
      const type = library ? "Static archive" : "ELF executable";
      if (new DataView(bytes.buffer, bytes.byteOffset).getUint32(0) !== (library ? 0x213c6172 : 0x7f454c46)) throw new Error(`Expected ${type}`);
      $("#result").textContent = `${type}\n${bytes.length} bytes\n\nSHA-256\n${digest.hash}`;
      download.href = URL.createObjectURL(new Blob([bytes]));
      download.download = plan.at(-1).file.split("/").at(-1);
      download.hidden = false;
    } else $("#result").textContent = new TextDecoder().decode(bytes) || "(empty file)";
    if (catalog) {
      status.textContent = hits === cards.length ? `Reused all ${hits} steps from cache.`
        : `Ran ${cards.length - hits} of ${cards.length} steps.` + (hits ? ` Reused ${hits} from cache.` : " Rebuild to reuse them.");
    } else status.textContent = `Build ${builds} · ${cards.length - hits} ran · ${hits} cached`;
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
    [...fields, manifest, $("#rules")].forEach(field => field.readOnly = pinned && fields.includes(field));
    button.textContent = "Rebuild";
    measure();
  }
}
const module = await WebAssembly.compileStreaming(fetch(new URL("./browser_build_bg.wasm", import.meta.url)));
const wasm = await init({ module_or_path: module });
function measure() {
  $("#memory").textContent = `Wasm: ${wasm.memory.buffer.byteLength / 1024} KiB in tab` +
    (evaluationBytes ? ` · ${evaluationBytes / 1024} KiB in last evaluation worker` : "");
}
if (catalog) {
  try {
    showSteps(await loadPlan(new AbortController().signal), "Ready");
  } catch (error) {
    $("#graph").textContent = String(error);
  }
}
measure();
button.onclick = build;
button.disabled = native && !pinned && !session;
status.textContent = button.disabled ? (device ? "Sign in to build" : "Sign in with the test account to build") : "Ready to build";
