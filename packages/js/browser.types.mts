import { Compute, createExecutor, workerFetch, type Run } from "@tuist/struo/browser/compute";
import { ActionKey, Cache, Graph, digest, init, type ActionResult } from "@tuist/struo/browser";
import { Cache as BrowserCache } from "@tuist/struo";
import { TabExecutor, serveTab, OAuth2Client, GitLabExecutor } from "@tuist/struo/browser/execution";

await init();
const selected: Cache = new BrowserCache({ databaseName: "conditional-export" });
await selected.close();
const cache = new Cache({ databaseName: "example" });
const blob: string = await cache.putBlob(new Uint8Array([1, 2, 3]));
const bytes: Uint8Array = await cache.getBlob(blob);
const key = new ActionKey("example").addBytes("input", bytes).addDigest("blob", digest(bytes));
const result: ActionResult = { exitCode: 0, stdout: blob };
await cache.putActionResult(result, key.digest());
key.free();
await cache.clear();
await cache.close();

// @ts-expect-error Browser caches do not accept filesystem roots.
new Cache({ localCacheRoot: "/tmp" });
// @ts-expect-error Browser caches do not materialize filesystem paths.
cache.putFile("/tmp/input");

const worker = serveTab({ memoryLimitBytes: 1024, handlers: { echo: async () => ({ exitCode: 0 }) } });
const executor = new TabExecutor();
await executor.execute({ operation: "echo", inputs: {}, args: [], memoryBytes: 1024 });
executor.close();
worker.close();
const auth = new OAuth2Client({
  clientId: "public-client", redirectUri: `${location.origin}/callback`, scopes: ["api"],
  authorizationEndpoint: "https://gitlab.com/oauth/authorize", tokenEndpoint: "https://gitlab.com/oauth/token",
});
const remote = new GitLabExecutor({ project: "example/compiler", auth });
await remote.get(123);

const reapiExecutor = createExecutor({ commands: { echo: ({ argv }) => ({ stdout: argv.slice(1).join(" ") }) } });
const reapi = new Compute({ url: "https://reapi.example.com", fetch: reapiExecutor.fetch, headers: { authorization: "Bearer token" } });
const ran: Run = await reapi.run({ argv: ["echo", "hi"], inputs: { "a.txt": "a" }, outputs: ["b.txt"], platform: { OSFamily: "linux" } });
const stdout: Uint8Array | undefined = ran.result.stdout ? await reapi.getBlob(ran.result.stdout) : undefined;
new Compute({ url: "https://reapi.example.com", fetch: workerFetch(new Worker("worker.js")) });
// @ts-expect-error A cache policy is one of three names.
await reapi.run({ argv: ["echo"], cachePolicy: "sometimes" });
void stdout;

const graph = Graph.fromFiles({ "in.txt": async signal => { signal.throwIfAborted(); return "words"; } })
  .target("genrule", "sorted", { srcs: ["in.txt"], outs: ["out"], cmd: "sort $< > $@" });
const built = await graph.build({ remote: reapi, targets: ["sorted"], config: { token: "sample" } });
await reapi.getBlob(built.targets.sorted.outputs[".struo/out/sorted/out"]);
// @ts-expect-error A browser graph cannot run on the local filesystem.
await graph.build({ remote: false });
