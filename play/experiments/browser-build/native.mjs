// Loopback gateway. Only the server chooses the destination and project.
import { connect, constants } from "node:http2";
import { once } from "node:events";
import { decode, encode, first, frame, text } from "../../../packages/js/lib/protobuf.mjs";
import { actionLimit, read, requestDigest } from "./gateway-policy.mjs";

function call(session, path, body, ms, remote) {
  const stream = session.request({ ":method": "POST", ":path": path,
    ...remote?.headers,
    "content-type": "application/grpc", te: "trailers", "grpc-timeout": `${ms}m` });
  stream.end(body);
  return stream;
}

async function* frames(stream) {
  let pending = Buffer.alloc(0);
  for await (const chunk of stream) {
    pending = Buffer.concat([pending, chunk]);
    while (pending.length >= 5) {
      const size = pending.readUInt32BE(1) + 5;
      if (pending[0] !== 0 || size > 4 * 1024 * 1024) throw Error("Unsupported response frame");
      if (pending.length < size) break;
      yield pending.subarray(0, size);
      pending = pending.subarray(size);
    }
  }
  if (pending.length) throw Error("Incomplete response");
}

// Execute only references a digest. Check the actual CAS bytes, even on
// warm builds where the client never uploads the Action.
async function lookup(session, key, remote) {
  const stream = call(session, read, frame([encode([[1, remote?.instance], [2, key]])]), 5000, remote);
  let limit;
  for await (const data of frames(stream)) {
    const entry = decode(first(decode(data.subarray(5)), 1));
    limit = actionLimit(key, first(entry, 2));
  }
  if (!limit) throw Error("Missing Action");
  return limit;
}

function cancel(session, name) {
  const path = "/google.longrunning.Operations/CancelOperation";
  const stream = call(session, path, frame([encode([[1, name]])]), 2000);
  const report = headers => {
    if (headers["grpc-status"] !== undefined) console.log(path, headers["grpc-status"]);
  };
  stream.on("response", report);
  stream.on("trailers", report);
  stream.on("error", () => console.log(path, "unavailable"));
  stream.setTimeout(2000, () => stream.close(constants.NGHTTP2_CANCEL));
  stream.resume();
}

export async function forward(req, res, path, dial = connect, remote) {
  const body = Buffer.from(await new Response(req).arrayBuffer());
  if (body[0] !== 0 || body.length < 5 || body.readUInt32BE(1) !== body.length - 5) return res.writeHead(400).end();
  const key = requestDigest(path, body.subarray(5));
  if (res.destroyed) return;
  const signal = remote?.controller.signal;
  if (signal?.aborted) return res.writeHead(401).end();
  let session = dial(remote?.storage ?? "http://127.0.0.1:50051");
  session.on("error", () => res.destroy());
  let operation, stream, status;
  const lifetime = new AbortController();
  function stop() {
    lifetime.abort();
    if (!remote && operation && !session.closed && !session.destroyed) {
      cancel(session, operation);
      operation = undefined;
    }
    if (stream) stream.close(constants.NGHTTP2_CANCEL);
    else session.destroy();
  }
  res.once("close", stop);
  const revoke = () => { stop(); res.destroy(); };
  signal?.addEventListener("abort", revoke, { once: true });
  let timer = setTimeout(stop, 5000);
  try {
    const ms = key ? await lookup(session, key, remote) : 30000;
    if (res.destroyed || lifetime.signal.aborted) return;
    if (remote && key) {
      session.close();
      session = dial("https://execution.tuist.dev");
      session.on("error", () => res.destroy());
    }
    clearTimeout(timer);
    const scoped = remote ? frame([Buffer.concat([encode([[1, remote.instance]]), body.subarray(5)])]) : body;
    stream = call(session, path, scoped, ms, remote);
    stream.on("response", headers => { status = headers; });
    stream.on("trailers", headers => { status = headers; });
    res.writeHead(200, { "content-type": "application/grpc-web+proto" });
    timer = setTimeout(() => {
      stop();
      res.end(frame([], { "grpc-status": "4", "grpc-message": "deadline exceeded" }));
    }, ms);
    for await (const data of frames(stream)) {
      if (key) {
        const update = decode(data.subarray(5));
        operation = first(update, 3) ? undefined : text(first(update, 1)) || operation;
      }
      if (!res.write(data)) await once(res, "drain", { signal: lifetime.signal });
    }
    if (!res.writableEnded && !res.destroyed) res.end(frame([], { "grpc-status": status?.["grpc-status"] ?? "2",
      "grpc-message": remote ? "" : status?.["grpc-message"] ?? "" }));
  } catch (error) {
    if (!lifetime.signal.aborted || error.name !== "AbortError") throw error;
  } finally {
    clearTimeout(timer);
    res.off("close", stop);
    signal?.removeEventListener("abort", revoke);
    if (operation) stop();
    session.close();
  }
}
