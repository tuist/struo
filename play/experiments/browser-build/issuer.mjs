import { createHash, randomBytes } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";

export const random = () => randomBytes(32).toString("base64url");
export const challenge = verifier => createHash("sha256").update(verifier).digest("base64url");
export const client = "struo-local";

export function store(dispose) {
  const entries = new Map();
  function remove(id) {
    const entry = entries.get(id);
    if (!entry) return;
    entries.delete(id);
    clearTimeout(entry.timer);
    dispose?.(entry.value);
  }
  return {
    clear() { for (const id of entries.keys()) remove(id); },
    add(value, seconds) {
      if (entries.size >= 128) remove(entries.keys().next().value);
      const id = random();
      const timer = setTimeout(remove, seconds * 1000, id).unref();
      entries.set(id, { value, timer, expires: Date.now() + seconds * 1000 });
      return id;
    },
    get(id, consume = false) {
      const entry = entries.get(id);
      if (consume || entry?.expires <= Date.now()) remove(id);
      if (entry?.expires > Date.now()) return entry.value;
    },
  };
}

// Disposable OAuth test double: one pre-signed-in identity, one project.
export async function startIssuer(redirect) {
  const codes = store();
  const tokens = store();
  const server = createServer({ requestTimeout: 5000, connectionsCheckingInterval: 500 }, async (req, res) => {
    res.setHeader("cache-control", "no-store");
    res.setHeader("referrer-policy", "no-referrer");
    res.setHeader("content-security-policy", "frame-ancestors 'none'");
    const deny = () => res.writeHead(403).end();
    try {
      if (req.headers.host !== `127.0.0.1:${server.address().port}` || req.headers.origin ||
          ["frame", "iframe", "object", "embed"].includes(req.headers["sec-fetch-dest"])) return deny();
      const registered = p => p.get("client_id") === client && p.get("redirect_uri") === redirect;
      if (req.method === "GET" && req.url.startsWith("/authorize?")) {
        const p = new URLSearchParams(req.url.slice(11));
        const state = p.get("state");
        const proof = p.get("code_challenge");
        if (!registered(p) || p.get("response_type") !== "code" || p.get("code_challenge_method") !== "S256" ||
            !state || !proof || !/^[\w-]{43}$/.test(proof)) return deny();
        const query = new URLSearchParams({ state, code: codes.add(proof, 60) });
        return res.writeHead(302, { location: `${redirect}?${query}` }).end();
      }
      if (req.method === "POST" && req.url === "/token" && Number(req.headers["content-length"]) <= 2048) {
        const p = new URLSearchParams(await new Response(req).text());
        const verifier = p.get("code_verifier");
        if (!registered(p) || p.get("grant_type") !== "authorization_code" || !verifier ||
            codes.get(p.get("code"), true) !== challenge(verifier)) return deny();
        const access_token = tokens.add("local-demo", 900);
        return res.writeHead(200, { "content-type": "application/json" })
          .end(JSON.stringify({ token_type: "Bearer", access_token, expires_in: 900 }));
      }
      const bearer = /^Bearer ([\w-]+)$/.exec(req.headers.authorization)?.[1];
      if (req.method === "GET" && req.url === "/project") {
        const project = tokens.get(bearer);
        if (project) return res.end(project);
      }
      if (req.method === "POST" && req.url === "/revoke") {
        tokens.get(bearer, true);
        return res.writeHead(204).end();
      }
      deny();
    } catch {
      deny();
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return server;
}
