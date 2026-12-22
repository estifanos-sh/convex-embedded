// Prints the argument and return validators each hosted endpoint exports, as Convex serializes
// them, by `<endpoint>Args` and `<endpoint>Returns`, and the request and answer every query's read
// adds to its own, by `readArgs` and `readReturns`. The endpoints are defined from the package's
// source, so the validators are what the next build serves, never a stale `dist`.
import { resolve } from "node:path";

import { runnerImport } from "vite-plus";

const [root, endpointsJson] = process.argv.slice(2);
const packageRoot = resolve(root);
const endpoints: string[] = JSON.parse(endpointsJson);

interface Server {
  defineEmbedded: (options: { component: object; modules: object; schema: unknown }) => object;
}

interface Schema {
  defineEmbeddedSchema: (tables: object) => unknown;
}

interface Read {
  readRequestValidator: () => { json: unknown };
  readAnsweredValidator: () => { json: unknown };
}

interface Chunks {
  chunkValidator: () => { json: unknown };
}

const load = async <T>(path: string): Promise<T> =>
  (
    await runnerImport<T>(resolve(packageRoot, path), {
      configFile: false,
      logLevel: "silent",
      root: packageRoot,
    })
  ).module;

const { defineEmbedded } = await load<Server>("src/server.ts");
const { defineEmbeddedSchema } = await load<Schema>("src/schema.ts");
const { readRequestValidator, readAnsweredValidator } = await load<Read>("src/server/page.ts");
const { chunkValidator } = await load<Chunks>("src/server/chunks.ts");

// The endpoints' validators do not depend on the component or the application's tables.
const embedded = defineEmbedded({ component: {}, modules: {}, schema: defineEmbeddedSchema({}) });

const exported = (endpoint: string, part: "exportArgs" | "exportReturns"): string => {
  const registered: unknown = Reflect.get(embedded, endpoint);
  const method: unknown =
    typeof registered === "function" ? Reflect.get(registered, part) : undefined;
  if (typeof method !== "function") throw new Error(`${endpoint} exports no ${part}`);
  const text: unknown = Reflect.apply(method, registered, []);
  if (typeof text !== "string") throw new Error(`${endpoint}.${part} is not JSON text`);
  return text;
};

const validators: Record<string, string> = {};
for (const endpoint of endpoints) {
  validators[`${endpoint}Args`] = exported(endpoint, "exportArgs");
  validators[`${endpoint}Returns`] = exported(endpoint, "exportReturns");
}
// docs/spec/sync/pages.yaml, Transport: every query's read takes and answers these beside its own
// arguments, so the wire digests them as an endpoint's.
validators.readArgs = JSON.stringify(readRequestValidator().json);
validators.readReturns = JSON.stringify(chunkValidator().json);
// docs/spec/sync/pages.yaml, Chunked: the answer its chunks spell.
validators.readAnswer = JSON.stringify(readAnsweredValidator().json);
process.stdout.write(JSON.stringify(validators));
