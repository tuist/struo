import { random, store } from "./issuer.mjs";

const issuer = "https://tuist.dev";
const cookie = (name, id, ttl) => `${name}=${id}; Path=/; Max-Age=${ttl}; HttpOnly; SameSite=Strict`;

export function deviceLogin(project, request = fetch) {
  if (!/^[a-zA-Z0-9_-]+\/[a-zA-Z0-9_.-]+$/.test(project) || /\/\.{1,2}$/.test(project)) throw Error("Expected account/project");
  const [account, instance] = project.split("/");
  const flows = store();
  const sessions = store(session => {
    delete session.headers.authorization;
    session.controller.abort();
  });
  const api = (path, options) => request(issuer + path, {
    redirect: "error", signal: AbortSignal.timeout(10000), ...options,
  });

  async function handle(req, res, value) {
    const end = status => res.writeHead(status).end();
    const json = (status, data) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(data));
    const id = value("struo_session");
    if (req.method === "GET") {
      const session = sessions.get(id);
      return json(session ? 200 : 401, { project, csrf: session?.csrf });
    }
    const flowId = value("struo_flow");
    if (req.url === "/device/start") {
      flows.get(flowId, true);
      const response = await api("/api/auth/device_codes", { method: "POST", body: "{}", headers: { "content-type": "application/json" } });
      if (!response.ok) return end(502);
      const { user_code, device_code, verification_uri, expires_in, interval } = await response.json();
      const url = new URL(verification_uri);
      if (url.origin !== issuer || url.pathname !== "/auth/device" || !/^[A-Za-z0-9-]{4,32}$/.test(user_code) ||
          typeof device_code !== "string" || !/^[\w-]+$/.test(device_code) || !Number.isSafeInteger(expires_in) || expires_in < 1 ||
          !Number.isSafeInteger(interval) || interval < 1) return end(502);
      const ttl = Math.min(expires_in, 300);
      const delay = interval * 1000;
      const flow = flows.add({ device_code, delay, next: Date.now() + delay }, ttl);
      res.setHeader("set-cookie", cookie("struo_flow", flow, ttl));
      return json(200, { code: user_code, url: issuer + url.pathname, delay });
    }
    if (req.url === "/device/cancel") {
      flows.get(flowId, true);
      return end(204);
    }
    if (req.url === "/device/poll") {
      const flow = flows.get(flowId);
      if (!flow) return end(410);
      if (Date.now() < flow.next) return end(202);
      flow.next = Date.now() + flow.delay;
      const response = await api(`/api/auth/device_code/${flow.device_code}`);
      if (response.status === 202 || response.status === 429 || response.status >= 500) return end(202);
      if (response.status !== 200) return end(410);
      const { access_token } = await response.json();
      const { exp } = JSON.parse(Buffer.from(access_token.split(".")[1], "base64url"));
      const headers = { authorization: `Bearer ${access_token}`, "x-tuist-account-handle": account };
      const grant = await api(`/api/remote-execution/${project}/capabilities`, { headers });
      if (!grant.ok) return end(grant.status === 403 ? 403 : 502);
      const { endpoint, cas_endpoint, client_cas_endpoint } = await grant.json();
      const storage = client_cas_endpoint ?? cas_endpoint;
      if (!/^(grpcs|https):\/\/execution\.tuist\.dev(:443)?\/?$/.test(endpoint) ||
          !/^(grpcs|https):\/\/[a-z0-9-]+\.(kura|cache)\.tuist\.dev(:443)?\/?$/.test(storage)) return end(502);
      const ttl = Math.min(exp - Math.ceil(Date.now() / 1000), 600);
      if (!Number.isSafeInteger(ttl) || ttl <= 0 || !flows.get(flowId, true)) return end(410);
      sessions.get(id, true);
      const sid = sessions.add({ csrf: random(), headers, instance, controller: new AbortController(),
        storage: storage.replace(/^grpcs:/, "https:") }, ttl);
      res.setHeader("set-cookie", [cookie("struo_session", sid, ttl), cookie("struo_flow", "", 0)]);
      return end(204);
    }
    const session = sessions.get(id);
    if (!session) return end(401);
    if (req.headers["x-project"] !== project || req.headers["x-csrf-token"] !== session.csrf) return end(403);
    if (req.url === "/logout") {
      sessions.get(id, true);
      flows.get(flowId, true);
      res.setHeader("set-cookie", cookie("struo_session", "", 0));
      return end(204);
    }
    return session;
  }
  return { handle, close() { flows.clear(); sessions.clear(); } };
}
