export type { ActionResult, CacheStats } from "./types.js";
import type { ActionResult, CacheStats } from "./types.js";
import type { Compute, Digest } from "./compute.mjs";

export type WasmInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

/** Await before creating caches or computing synchronous digests. */
export function init(options?: { module_or_path: WasmInput | Promise<WasmInput> }): Promise<void>;
export class StruoError extends Error {}
export function digest(bytes: Uint8Array | string): string;

export type TargetArgument = string | number | boolean | null | TargetArgument[] | { [key: string]: TargetArgument };
export type FileContent = string | Uint8Array | ArrayBuffer | { base64: string } | Digest;
export type GraphFile = FileContent | { directory: true } | ((signal: AbortSignal) => FileContent | Promise<FileContent>);

export class Graph {
  private constructor();
  /** Select a directory or struo.star path inside the supplied files. */
  static fromWorkspace(path: string, files: Record<string, GraphFile>): Graph;
  static fromStarlark(source: string, files?: Record<string, GraphFile>): Graph;
  /** A trusted workspace snapshot. Loads struo.star when present, otherwise accepts targets. */
  static fromFiles(files: Record<string, GraphFile>): Graph;
  target(kind: string, name: string, args?: Record<string, TargetArgument>): this;
  build(options: BuildOptions): Promise<BuildResult>;
}

export interface BuildOptions {
  /** The executor and content store for this build. */
  remote: Compute;
  targets?: string[];
  config?: { token?: string; os?: string; arch?: string };
  /** Byte budget for concurrent work and reading local inputs. */
  memoryLimit?: number;
  /** Execution timeout per remote command. */
  timeoutMs?: number;
  onEvent?: (event: BuildEvent) => void;
  signal?: AbortSignal;
}

export type BuildEvent =
  | { type: "planned"; count: number }
  | { type: "targetStarted"; target: string }
  | { type: "actionFinished"; target: string; name: string; succeeded: boolean; cached: boolean; exitCode: number; durationMs: number }
  | { type: "targetFinished"; target: string; succeeded: boolean; cached: boolean; durationMs: number }
  | { type: "log"; stream: "stdout" | "stderr"; text: string }
  | { type: "dropped"; count: number };

export interface BuildResult {
  targets: Record<string, BuiltTarget>;
}

export interface BuiltTarget {
  kind: string;
  cached: boolean;
  /** SHA-256 of the last remote action, or null for targets that only forward files. */
  actionDigest: string | null;
  /** Read an output with remote.getBlob(digest). */
  outputs: Record<string, Digest>;
}

export class BuildError extends StruoError {
  kind: "invalidGraph" | "buildFailed" | "misconfigured" | "exhausted" | "execution";
  code: string | null;
  target: string | null;
  attribute: string | null;
  repairs: string[];
}

export class ActionKey {
  constructor(namespace: string);
  addBytes(label: string, bytes: Uint8Array | string): this;
  addDigest(label: string, digest: string): this;
  digest(): string;
  /** Release the Wasm hash state when finished with this builder. */
  free(): void;
}

export interface CacheOptions {
  databaseName?: string;
}

export class Cache {
  constructor(options?: CacheOptions);
  version(): string;
  digest(bytes: Uint8Array | string): string;
  putBlob(bytes: Uint8Array | string): Promise<string>;
  getBlob(digest: string): Promise<Uint8Array>;
  hasBlob(digest: string): Promise<boolean>;
  putActionResult(result: ActionResult, actionDigest: string): Promise<boolean>;
  getActionResult(actionDigest: string): Promise<ActionResult | null>;
  forgetAction(actionDigest: string): Promise<boolean>;
  stats(): Promise<CacheStats>;
  /** Clear blobs and action results in this database atomically. */
  clear(): Promise<void>;
  /** Close this instance without deleting its persisted data. */
  close(): Promise<void>;
}
