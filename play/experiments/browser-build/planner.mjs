import init, { analyze, evaluate, schedule } from "./browser_build.js";

const validName = value => typeof value === "string" && /^[\w][\w.-]{0,47}$/.test(value);

function dependencies({ name, srcs, attrs = {}, kind, ...extra }, paths, modules) {
  if (kind === "alias" && validName(name) && srcs == null && !Object.keys(extra).length &&
      Object.keys(attrs).length === 1 && typeof attrs.actual === "string" && attrs.actual.startsWith("./")) {
    return [name, [attrs.actual.slice(2)]];
  }
  if (!validName(name) || Object.keys(extra).length || !Array.isArray(srcs)) {
    throw Error("Use root targets with a name and a list of sources");
  }
  if (kind === "genrule") {
    if (!Array.isArray(attrs.outs) || attrs.outs.length !== 1 || !validName(attrs.outs[0]) ||
        Object.keys(attrs).some(key => !["cmd", "cmd_bash", "outs"].includes(key))) {
      throw Error(`${name}: use cmd or cmd_bash and one output filename`);
    }
  } else if (!["filegroup", "c_library"].includes(kind) || Object.keys(attrs).length) {
    throw Error(`${name}: unsupported rule or attributes`);
  }
  return [name, srcs.filter(path => !paths.includes(path)).map(path => {
    if (path === "struo.star" || Object.hasOwn(modules, path) || paths.some(p => p.startsWith(`${path}/`))) {
      throw Error(`${name}: modules and directories are evaluation-only inputs: ${path}`);
    }
    if (typeof path !== "string" || !path.startsWith("./")) throw Error(`${name}: unknown input ${path}`);
    return path.slice(2);
  })];
}

// Match the rule's expanded action, never user-supplied patterns or partial commands.
function adapt({ name, action, kind }, producers, native) {
  const { argv, inputs, outputs: [file], env } = action;
  const refs = inputs.map(path => {
    if (!producers.has(path)) throw Error(`${name}: missing input ${path}`);
    return producers.get(path);
  });
  const [a, b] = inputs;
  const command = argv[2];
  const shell = argv[0] === "/bin/bash" && argv[1] === "-c" && (
    (inputs.length === 1 && command === `sed 's/@ANSWER@/42/' ${a} > ${file}`) ||
    (inputs.length === 1 && command === `gcc -c ${a} -o ${file}`) ||
    (inputs.length === 2 && b.endsWith(".h") && command === `gcc -Os -c ${a} -o ${file}`) ||
    (inputs.length === 2 && command === `gcc ${a} ${b} -o ${file}`) ||
    (inputs.length === 1 && command === `strip -o ${file} ${a}`));
  if (native && (kind === "c_library" || shell)) {
    return { name, argv, env, file, output: file, inputs: Object.fromEntries(inputs.map((path, i) => [path, refs[i]])) };
  }
  if (!native) {
    const templates = [
      ["scan data/north.txt data/south.txt > .struo/out/scan/scan.json", ["north", "south"], "scan", "scan.json"],
      [`sort ${a} > ${file}`, ["source"], "sort", "sorted"],
      [`sort ${a} ${b} > ${file}`, ["left", "right"], "merge", "merged"],
      [`uniq ${a} > ${file}`, ["merged"], "unique", "catalog.txt"],
    ];
    for (const [expected, slots, op, output] of templates) {
      if (command === expected && inputs.length === slots.length) {
        return { name, argv: [op], output, file, inputs: Object.fromEntries(slots.map((slot, i) => [slot, refs[i]])) };
      }
    }
  }
  throw Error(`${name}: this executor only runs the example commands`);
}

self.onmessage = async ({ data: { module, source, paths, modules, native, platform } }) => {
  try {
    const wasm = await init({ module_or_path: module });
    const targets = JSON.parse(evaluate(source, paths, JSON.stringify(modules)));
    const ordered = [];
    await schedule(JSON.stringify(targets.map(t => dependencies(t, paths, modules))), i => {
      ordered.push(targets[i]);
      return 0;
    });
    const request = { targets: ordered, platform };
    const results = new Map(JSON.parse(analyze(JSON.stringify(request))).map(t => [t.name, t]));
    const actions = targets.flatMap(({ name, kind }) => results.get(name).actions.map(action => ({
      name: kind === "c_library" ? action.display_name : name, action, kind,
    })));
    if (!results.get(targets.at(-1).name).actions.length) throw Error("End the demo with a build action");
    const producers = new Map(paths.map(path => [path, path]));
    actions.forEach(({ action }, i) => producers.set(action.outputs[0], i));
    const plan = actions.map(action => adapt(action, producers, native));
    self.postMessage({ plan, memory: wasm.memory.buffer.byteLength });
  } catch (e) {
    const message = String(e);
    self.postMessage({ error: message.match(/^error: fail: (.+)$/m)?.[1] ?? message });
  }
};
