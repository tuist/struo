export type { ActionResult, CacheStats } from "./types";
import type { ActionResult, CacheStats } from "./types";

/** What went wrong, for a program to react to. A later version can add kinds. */
export type ErrorKind =
  /** The content is not cached. */
  | "notFound"
  /** A cache or provider did not answer. Trying again may work. */
  | "unavailable"
  /** Credentials were rejected. */
  | "refused"
  /** Credentials are missing. */
  | "unauthenticated"
  /** The workspace or the choice of provider needs fixing. */
  | "misconfigured"
  /** The graph, or the choice of what to build, needs fixing. */
  | "invalidGraph"
  /** A target of a valid graph did not build. */
  | "buildFailed"
  /** No provider in the pool can run the command. */
  | "unplaceable"
  /** Struo could not start, run or capture the command. */
  | "execution"
  | "cancelled"
  | "invalidArgument"
  | "invalidDigest"
  | "invalidPath"
  | "corrupt"
  | "protocol"
  | "exhausted"
  | "io"
  | "internal"
  | "other"
  | (string & {});

export class StruoError extends Error {
  /** React to this instead of the message, which is written for people. */
  readonly kind: ErrorKind;
}

/**
 * Cache and execution providers that override the ones a workspace and the
 * user's configuration declare.
 */
export interface Infrastructure {
  /** By name, the arguments `infrastructure(...)` takes in `struo.star`. */
  providers?: Record<string, { kind: string; [argument: string]: unknown }>;
  /** A provider's name, or an object as `use_infrastructure(cache = ...)` takes. */
  cache?: string | { provider: string; [field: string]: unknown };
  /** A provider's name, or an object as `use_infrastructure(execution = ...)` takes. */
  execution?: string | { provider: string; [field: string]: unknown };
  /**
   * Values for environment variables that providers read. They replace the
   * variables of this process, for this cache only.
   */
  credentials?: Record<string, string>;
}

export interface CacheOptions {
  /** Keeps local entries in this directory. */
  localCacheRoot?: string;
  /** Uses the cache the command line uses in this directory. */
  workspaceRoot?: string;
  /** Overrides what the workspace and the environment choose. */
  infrastructure?: Infrastructure;
}

export class Cache {
  constructor(options?: CacheOptions);
  version(): string;
  /**
   * Strings use Unicode Transformation Format, 8-bit before hashing.
   */
  digest(bytes: Buffer | Uint8Array | string): string;
  /**
   * Strings use Unicode Transformation Format, 8-bit before being stored.
   *
   * Use putFile for large blobs to avoid loading the complete payload into
   * JavaScript memory.
   */
  putBlob(bytes: Buffer | Uint8Array | string): Promise<string>;
  putFile(path: string): Promise<string>;
  /** Stores a file or directory as an action input and returns its digest. */
  putTree(path: string): Promise<string>;
  /** Restores a stored file or directory, such as an action output, at a path. */
  getTree(digest: string, path: string): Promise<boolean>;
  getBlob(digest: string): Promise<Buffer>;
  getBlobToFile(digest: string, path: string): Promise<number>;
  hasBlob(digest: string): Promise<boolean>;
  putActionResult(result: ActionResult, actionDigest: string): Promise<boolean>;
  getActionResult(actionDigest: string): Promise<ActionResult | null>;
  forgetAction(actionDigest: string): Promise<boolean>;
  stats(): Promise<CacheStats>;
  /**
   * Removes the least recently used local entries until the cache holds at
   * most `maxBytes`. Entries used within the last hour are kept.
   */
  collectGarbage(options: { maxBytes: number }): Promise<GarbageReport>;
}

export interface GarbageReport {
  bytesBefore: number;
  bytesAfter: number;
  removed: number;
}

/**
 * A provider binding, as in `use_infrastructure(...)` in `struo.star`:
 * `provider`, optional `executor`, `environment`, and `properties`.
 */
export interface ExecutionProvider {
  provider: string;
  executor?: string;
  environment?: string;
  account?: string;
  project?: string;
  properties?: Record<string, unknown>;
}

export interface ComputeOptions {
  /** Infrastructure name to use from the cache's workspace. */
  provider?: string;
  /** Providers in order of preference, instead of the workspace's. */
  pool?: ExecutionProvider[];
  /** Directory for cleanup records of remote sandboxes. */
  stateRoot?: string;
}

export interface RemoteAction {
  argv: string[];
  env?: Record<string, string>;
  cwd?: string;
  /** Paths relative to the action root, mapped to digests from putTree. */
  inputs?: Record<string, string>;
  outputs?: string[];
  cpus?: number;
  memoryBytes?: number;
  timeoutMs?: number;
  /** Such as `linux/aarch64`. */
  platform?: string;
  cachePolicy?: "readWrite" | "writeOnly" | "off";
  /** Also place a sized action on providers that do not declare their machine size. */
  acceptUndeclaredSize?: boolean;
}

export interface Run {
  actionDigest: string;
  /** Name of the infrastructure that ran the action or held its result. */
  placement: string;
  cached: boolean;
  result: ActionResult;
}

export class Compute {
  constructor(options?: ComputeOptions);
  /**
   * Runs `action` on the first provider whose declared limits fit it, or
   * returns its cached result. Aborting `signal` cancels the action.
   */
  run(cache: Cache, action: RemoteAction, options?: { signal?: AbortSignal }): Promise<Run>;
}

/** A value a target's argument takes in `struo.star`. */
export type TargetArgument =
  | string
  | number
  | boolean
  | null
  | TargetArgument[]
  | { [key: string]: TargetArgument };

/**
 * Targets to build and how they depend on each other. A target has the same
 * cache key as the same one in `struo.star`, so programs and the command line
 * reuse each other's results.
 */
export class Graph {
  /**
   * An empty graph whose targets read their files below `root`. If `root` holds
   * a `struo.star`, its settings and target kinds apply, but not its targets.
   */
  constructor(root: string);
  /** A workspace directory or its struo.star file. Name what to build in `targets`. */
  static fromWorkspace(root: string): Graph;
  static fromStarlark(source: string, files?: Parameters<typeof Graph.fromFiles>[0]): Graph;
  /** A trusted snapshot. Loads struo.star if present, otherwise accepts targets. Requires a cache to build. */
  static fromFiles(files: Record<string,
    | string
    | Uint8Array
    | { digest: string }
    | { directory: true }
    | { base64: string; executable?: boolean }
  >): Graph;
  /**
   * Adds a target with the arguments its kind takes in `struo.star`. The part of
   * `name` before its last `/` is the directory its files are relative to.
   */
  target(kind: string, name: string, args?: Record<string, TargetArgument>): this;
  /** Builds targets. Throws a `BuildError` when the graph cannot be built. */
  build(options?: BuildOptions): Promise<BuildResult>;
}

export interface BuildOptions {
  /** What to build, with its dependencies. By default, every target added to the graph. */
  targets?: string[];
  /**
   * Where commands run: `true` for the provider the workspace chooses, the name
   * of one it declares, or a provider. By default, this machine.
   */
  remote?: boolean | string | ExecutionProvider;
  /** Used instead of the cache the graph's root configures. */
  cache?: Cache;
  /** Build settings, as `--config` takes. */
  config?: Record<string, string>;
  /**
   * Bytes of memory to reserve for this build's work on this machine. Builds
   * share two thirds of the machine's memory, and one waits until its part is
   * free. By default a quarter of that, and at least 1 GiB, with `remote`, and
   * all of it without.
   */
  memoryLimit?: number;
  /** Called with progress. A build stops when this throws. */
  onEvent?: (event: BuildEvent) => void;
  /** Aborting stops the build. A provider may finish a command it has started. */
  signal?: AbortSignal;
}

export type BuildEvent =
  | { type: "planned"; count: number }
  | { type: "targetStarted"; target: string }
  | {
      type: "actionFinished";
      target: string;
      name: string;
      succeeded: boolean;
      cached: boolean;
      exitCode: number;
      durationMs: number;
    }
  | {
      type: "targetFinished";
      target: string;
      succeeded: boolean;
      cached: boolean;
      durationMs: number;
    }
  | { type: "log"; stream: "stdout" | "stderr"; text: string }
  /** Events were lost because they came faster than they were read. */
  | { type: "dropped"; count: number };

export interface BuildResult {
  /** The requested targets by name. */
  targets: Record<string, BuiltTarget>;
}

export interface BuiltTarget {
  kind: string;
  cached: boolean;
  actionDigest: string;
  /**
   * Output paths relative to the graph's root, with the digest that
   * `Cache#getTree` restores each from, or `null` when it is not in the cache.
   */
  outputs: Record<string, string | null>;
}

export class BuildError extends StruoError {
  /** Names the mistake in a graph, such as `unknown_target_kind`. */
  code: string | null;
  /** The target at fault, when it is known. */
  target: string | null;
  attribute: string | null;
  repairs: string[];
}

export class ActionKey {
  constructor(namespace: string);
  addBytes(label: string, bytes: Buffer | Uint8Array | string): this;
  addDigest(label: string, digest: string): this;
  digest(): string;
}

/**
 * Strings use Unicode Transformation Format, 8-bit before hashing.
 */
export function digest(bytes: Buffer | Uint8Array | string): string;
