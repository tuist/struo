import { readFile } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import { arch, platform } from "node:os";

const root = new URL("../../../crates/struo-frontend/prelude/examples/c-library-generated-header/", import.meta.url);
const paths = ["struo.star", "src/answer.c", "config.h.in"];
export const files = Object.fromEntries(await Promise.all(paths.map(async path =>
  [path, await readFile(new URL(path, root), "utf8")])));
const tools = { cc: "/usr/bin/cc", ar: "/usr/bin/ar", bash: "/bin/bash" };
const probes = Object.fromEntries(Object.values(tools).map(tool => [JSON.stringify([tool, "--version"]),
  execFileSync(tool, ["--version"], { encoding: "utf8", env: { PATH: "/usr/bin:/bin" } })]));
export const machine = { os: platform(), arch: arch() === "x64" ? "x86_64" : arch(), tools, probes };
