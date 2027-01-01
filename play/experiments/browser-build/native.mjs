// Loopback test only. This forwards commands to a trusted, disposable worker.
import { connect, constants } from "node:http2";
import { frame } from "../../../packages/js/lib/protobuf.mjs";

export async function forward(req, res, path) {
  const session = connect("http://127.0.0.1:50051");
  session.on("error", () => res.destroy());
  const stream = session.request({ ":method": "POST", ":path": path, "content-type": "application/grpc", te: "trailers" });
  res.on("close", () => {
    if (!res.writableEnded) {
      console.log("client cancelled", path);
      stream.close(constants.NGHTTP2_CANCEL);
    }
    session.close();
  });
  let status;
  stream.on("response", headers => { status = headers; });
  stream.on("trailers", headers => { status = headers; });
  req.pipe(stream);
  res.writeHead(200, { "content-type": "application/grpc-web+proto" });
  try {
    for await (const chunk of stream) res.write(chunk);
    const code = status?.["grpc-status"] ?? "2";
    console.log(path, code);
    res.end(frame([], { "grpc-status": code, "grpc-message": status?.["grpc-message"] ?? "" }));
  } catch {
    res.destroy();
  }
}
