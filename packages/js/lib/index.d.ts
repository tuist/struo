export type { ActionResult, CacheStats } from "./types";
import type { ActionResult, CacheStats } from "./types";

export class StruoError extends Error {}

export interface CacheOptions {
  localCacheRoot?: string;
  workspaceRoot?: string;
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
