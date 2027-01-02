import { challenge, client, random, startIssuer, store } from "./issuer.mjs";
import { forward } from "./native.mjs";
import { deviceLogin } from "./device.mjs";

const cookie = (key, value, seconds, path = "/") =>
  `${key}=${value}; Path=${path}; Max-Age=${seconds}; HttpOnly; SameSite=Strict`;

export async function createGateway(port, { project: target, fetch, dial } = {}) {
  const host = `127.0.0.1:${port}`;
  const origin = `http://${host}`;
  const registration = { client_id: client, redirect_uri: `${origin}/callback` };
  const device = target && deviceLogin(target, fetch);
  const issuer = !device && await startIssuer(registration.redirect_uri);
  const base = issuer && `http://127.0.0.1:${issuer.address().port}`;
  const request = (path, options) => globalThis.fetch(base + path, {
    ...options, redirect: "error", signal: AbortSignal.timeout(3000),
  });
  const pending = store();
  const sessions = store();

  async function handle(req, res) {
    res.setHeader("cache-control", "no-store");
    res.setHeader("referrer-policy", "no-referrer");
    res.setHeader("x-frame-options", "DENY");
    res.setHeader("content-security-policy", "frame-ancestors 'none'; base-uri 'none'; connect-src 'self'");
    const deny = (status = 403) => res.writeHead(status).end();
    const h = req.headers;
    const get = req.method === "GET";
    if (h.host !== host || !/^\/(?!\/)/.test(req.url) || (h.origin !== undefined && h.origin !== origin) ||
        ["iframe", "frame", "object", "embed"].includes(h["sec-fetch-dest"])) return deny();
    const cookies = (h.cookie ?? "").split(/;\s*/);
    const value = key => cookies.find(c => c.startsWith(`${key}=`))?.slice(key.length + 1);
    const id = value("struo_session");
    const site = h["sec-fetch-site"];
    if (!device && get && req.url === "/login") {
      if (site && site !== "none" && site !== "same-origin") return deny();
      const verifier = random();
      const state = random();
      const flow = pending.add({ state, verifier }, 120);
      const params = new URLSearchParams({ ...registration, response_type: "code", state,
        code_challenge_method: "S256", code_challenge: challenge(verifier) });
      return res.writeHead(302, { location: `${base}/authorize?${params}`,
        "set-cookie": cookie("struo_flow", flow, 120, "/callback") }).end();
    }
    if (!device && get && req.url.startsWith("/callback?")) {
      const p = new URL(req.url, origin).searchParams;
      const flow = pending.get(value("struo_flow"), true);
      if (!flow || p.getAll("state").length !== 1 || p.get("state") !== flow.state ||
          p.getAll("code").length !== 1 || p.has("error")) return deny();
      const response = await request("/token", { method: "POST", body: new URLSearchParams({
        ...registration, grant_type: "authorization_code", code: p.get("code"), code_verifier: flow.verifier,
      }) });
      if (!response.ok) return deny();
      const { access_token, expires_in } = await response.json();
      sessions.get(id, true);
      const sid = sessions.add({ token: access_token, csrf: random() }, expires_in);
      return res.writeHead(303, { location: "/", "set-cookie": [cookie("struo_session", sid, expires_in),
        cookie("struo_flow", "", 0, "/callback")] }).end();
    }
    if (get && req.url !== "/session") return; // Static preview files.
    if (site !== "same-origin" && (!get || site !== undefined)) return deny();
    if (!get && (req.method !== "POST" || h.origin !== origin)) return deny();
    if (device) {
      const remote = await device.handle(req, res, value);
      if (res.writableEnded) return;
      return dispatch(req, res, remote);
    }
    const session = sessions.get(id);
    if (!session) return deny(401);
    const headers = { authorization: `Bearer ${session.token}` };
    const grant = await request("/project", { headers });
    if (!grant.ok) return deny(401);
    const project = await grant.text();
    if (project !== "local-demo") return deny();
    if (get) return res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ csrf: session.csrf, project }));
    if (h["x-csrf-token"] !== session.csrf || h["x-project"] !== project) return deny();
    if (req.url === "/logout") {
      sessions.get(id, true);
      await request("/revoke", { method: "POST", headers });
      return res.writeHead(204, { "set-cookie": cookie("struo_session", "", 0) }).end();
    }
    return dispatch(req, res);
  }
  function dispatch(req, res, remote) {
    const h = req.headers;
    const route = /^\/executor\/[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}(\/[^?]+)$/.exec(req.url)?.[1];
    if (!route || h["content-type"] !== "application/grpc-web+proto" || h["x-upstream"] !== undefined) return res.writeHead(403).end();
    if (!(Number(h["content-length"]) <= 65536)) return res.writeHead(413).end();
    return forward(req, res, route, dial, remote);
  }
  return { handle, close: () => device ? device.close() : issuer.close() };
}
