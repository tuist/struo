import { createHash } from "node:crypto";
import { SERVICE } from "../../../packages/js/lib/reapi.mjs";

export const execute = `/${SERVICE}.Execution/Execute`;
const cas = `/${SERVICE}.ContentAddressableStorage`;
export const read = `${cas}/BatchReadBlobs`;
const upload = `${cas}/BatchUpdateBlobs`;
const routes = new Set([execute, read, upload, `${cas}/FindMissingBlobs`,
  `/${SERVICE}.Capabilities/GetCapabilities`, `/${SERVICE}.ActionCache/GetActionResult`]);

function requireValid(valid) {
  if (!valid) throw Error("Invalid local execution request");
}

// Only the demo's small positive varints and byte strings. Reject ambiguous
// singular fields rather than relying on another decoder's merge semantics.
function fields(bytes, repeated) {
  requireValid(Buffer.isBuffer(bytes));
  let pos = 0;
  function integer() {
    let n = 0;
    for (let i = 0; i < 5; i++) {
      const b = bytes.readUInt8(pos++);
      n += (b & 127) * 128 ** i;
      if (b < 128) return n;
    }
    throw Error("Oversized integer");
  }
  const values = new Map();
  while (pos < bytes.length) {
    const key = bytes[pos++];
    const id = key >> 3;
    requireValid(id && key < 128 && [0, 2].includes(key % 8));
    const n = integer();
    let value = n;
    if (key % 8 === 2) {
      requireValid(pos + n <= bytes.length);
      value = bytes.subarray(pos, pos + n);
      pos += n;
    }
    if (id === repeated) {
      if (!values.has(id)) values.set(id, []);
      values.get(id).push(value);
    } else {
      requireValid(!values.has(id));
      values.set(id, value);
    }
  }
  return values;
}

function digest(bytes) {
  const d = fields(bytes);
  const hash = d.get(1)?.toString();
  const size = d.get(2) ?? 0;
  requireValid(/^[a-f0-9]{64}$/.test(hash) && Number.isInteger(size) && size <= 65536);
  return { hash, size };
}

function checkBlob(key, data) {
  const { hash, size } = digest(key);
  requireValid(size === data.length && hash === createHash("sha256").update(data).digest("hex"));
}

export function requestDigest(route, message) {
  requireValid(routes.has(route));
  const request = fields(message, route.startsWith(cas) ? 2 : undefined);
  requireValid(!request.has(1)); // Only the default instance.
  if (route === upload) {
    for (const item of request.get(2) ?? []) {
      const entry = fields(item);
      requireValid(!entry.has(3));
      checkBlob(entry.get(1), entry.get(2) ?? Buffer.alloc(0));
    }
  }
  if (route === execute) {
    requireValid(!request.has(9)); // Default SHA-256 digest function.
    const key = request.get(6);
    digest(key);
    return key;
  }
}

export function actionLimit(key, data) {
  checkBlob(key, data);
  const duration = fields(fields(data).get(6));
  const seconds = duration.get(1) ?? 0;
  const nanos = duration.get(2) ?? 0;
  requireValid(Number.isInteger(seconds) && Number.isInteger(nanos) && nanos < 1e9);
  const ms = seconds * 1000 + nanos / 1e6;
  requireValid(ms > 0 && ms <= 30000);
  return Math.ceil(ms);
}
