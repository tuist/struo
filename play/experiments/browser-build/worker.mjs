import { createExecutor, serveWorker } from "./compute.mjs";
import { commands } from "./commands.mjs";
serveWorker(createExecutor({ commands }));
