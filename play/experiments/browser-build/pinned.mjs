import { execFile } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { promisify } from "node:util";

const exec = promisify(execFile);
const objects = ["example", "linenoise"].map(name => `.struo/out/${name}/${name}.o`);
const linked = ".struo/out/link/example";
const release = ".struo/out/release/linenoise_example";
const header = ".struo/out/config_header/config.h";
const object = ".struo/out/answer/objects/src/answer.c.o";
const archive = ".struo/out/answer/libanswer.a";
const recipes = [
  { argv: ["sed", "s/@ANSWER@/42/", "config.h.in"], inputs: ["config.h.in"], output: header,
    request: ["/bin/bash", "-c", `sed 's/@ANSWER@/42/' config.h.in > ${header}`], stdout: true },
  { argv: ["cc", "-c", "src/answer.c", "-o", object, "-I", dirname(header)], inputs: ["src/answer.c", header], output: object, direct: true },
  { argv: ["ar", "crs", archive, object], inputs: [object], output: archive, direct: true },
  ...["example", "linenoise"].map((name, i) => ({
    argv: ["gcc", "-Os", "-c", `src/${name}.c`, "-o", objects[i]],
    inputs: [`src/${name}.c`, "src/linenoise.h"], output: objects[i],
  })),
  { argv: ["gcc", ...objects, "-o", linked], inputs: objects, output: linked },
  { argv: ["strip", "-o", release, linked], inputs: [linked], output: release },
];
let running = 0;

// Only server-owned paths, arguments and bytes ever reach the compiler.
export function pinnedCommands(fixture) {
  const trusted = new Map(Object.entries(fixture).map(([path, text]) => [path, Buffer.from(text)]));
  async function run({ argv, files, signal }) {
    const recipe = recipes.find(r => JSON.stringify(argv) === JSON.stringify(r.request ?? (r.direct
      ? [`/usr/bin/${r.argv[0]}`, ...r.argv.slice(1)] : ["/bin/bash", "-c", r.argv.join(" ")])));
    if (!recipe || files.size !== recipe.inputs.length ||
        !recipe.inputs.every(path => files.has(path) && trusted.get(path)?.equals(files.get(path)))) {
      return { exitCode: 1, stderr: "Only the pinned project and its original commands are available." };
    }
    if (running >= 2) return { exitCode: 1, stderr: "Worker busy. Try again." };
    running++;
    let cwd;
    try {
      cwd = await mkdtemp(join(tmpdir(), "struo-pinned-"));
      const { inputs, output, argv: [program, ...args] } = recipe;
      for (const path of [...inputs, output]) await mkdir(join(cwd, dirname(path)), { recursive: true });
      for (const path of inputs) await writeFile(join(cwd, path), trusted.get(path));
      const { stdout } = await exec(`/usr/bin/${program}`, args, { cwd, signal, timeout: 10000, encoding: "buffer", env: { PATH: "/usr/bin:/bin", TMPDIR: cwd } });
      const bytes = recipe.stdout ? stdout : await readFile(join(cwd, output));
      trusted.set(output, bytes);
      return { files: { [output]: bytes } };
    } finally {
      running--;
      if (cwd) await rm(cwd, { recursive: true, force: true });
    }
  }
  return Object.assign(Object.create(null), { "/bin/bash": run, "/usr/bin/cc": run, "/usr/bin/ar": run });
}
