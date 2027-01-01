import init, { evaluate } from "./browser_build.js";

// Only these templates have matching executors. Never pass manifest text to a shell.
function lower({ name, srcs, attrs, kind, ...extra }, names, paths, native) {
  if (kind !== "genrule" || Object.keys(extra).length || !Array.isArray(srcs) ||
      !Array.isArray(attrs?.outs) || attrs.outs.length !== 1 || Object.keys(attrs).length !== 2 ||
      !/^[\w.-]+$/.test(attrs.outs[0]) || typeof attrs.outs[0] !== "string") {
    throw Error(`${name}: use genrule with name, srcs, cmd and one output`);
  }
  const refs = srcs.map(path => {
    if (paths.includes(path)) return path;
    if (typeof path === "string" && path.startsWith("./") && names.has(path.slice(2))) return names.get(path.slice(2));
    throw Error(`${name}: unknown input ${path}`);
  });
  const templates = native ? [
    ["gcc -c $< -o $@", ["input.c"], ["/usr/bin/gcc", "-c", "input.c", "-o", "obj"], "obj"],
    ["gcc $(SRCS) -o $@", ["main.o", "value.o"], ["/usr/bin/gcc", "main.o", "value.o", "-o", "app"], "app"],
    ["strip -o $@ $<", ["app"], ["/usr/bin/strip", "-o", "release", "app"], "release"],
  ] : [
    ["sort $< > $@", ["source"], ["sort"], "sorted"],
    ["sort $(SRCS) > $@", ["left", "right"], ["merge"], "merged"],
    ["uniq $< > $@", ["merged"], ["unique"], "catalog.txt"],
  ];
  const template = templates.find(([cmd]) => cmd === attrs.cmd);
  if (!template) throw Error(`${name}: this demo only runs the example commands`);
  const [, slots, argv, output] = template;
  if (slots.length !== refs.length) throw Error(`${name}: expected ${slots.length} input(s), got ${refs.length}`);
  return { name, argv, output, file: attrs.outs[0], inputs: Object.fromEntries(slots.map((slot, i) => [slot, refs[i]])) };
}

self.onmessage = async ({ data: { module, source, paths, native } }) => {
  try {
    const wasm = await init({ module_or_path: module });
    const targets = JSON.parse(evaluate(source, paths));
    if (!targets.length || targets.length > 16) throw Error("Declare 1 to 16 genrules");
    const names = new Map();
    for (const { name } of targets) {
      if (typeof name !== "string" || !/^[\w.-]{1,48}$/.test(name) || names.has(name)) throw Error(`Invalid or repeated target: ${name}`);
      names.set(name, names.size);
    }
    const plan = targets.map(t => lower(t, names, paths, native));
    self.postMessage({ plan, memory: wasm.memory.buffer.byteLength });
  } catch (e) {
    self.postMessage({ error: String(e) });
  }
};
