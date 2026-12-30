// Prints each hosted endpoint's argument validator as it exports it, by `<endpoint>Args`, and its
// answer's validator, by `<endpoint>Returns`, as Convex serializes either (docs/spec/sync/contracts.yaml,
// Wire: the push's answer validator is digested, never run), and the request and answer every query's read
// adds to its own, by `readArgs` and `readReturns`. The endpoints are defined from the package's
// source, so the validators are what the next build serves, never a stale `dist`.
import { resolve } from "node:path";

import { runnerImport } from "vite-plus";

import type * as Pulls from "../../packages/embedded/src/server/pull.ts";
import type * as Push from "../../packages/embedded/src/server/push.ts";

const [root, endpointsJson] = process.argv.slice(2);
const packageRoot = resolve(root);
const endpoints: string[] = JSON.parse(endpointsJson);

interface Server {
  defineEmbedded: (options: { component: object; modules: object; schema: unknown }) => object;
}

interface Schema {
  defineEmbeddedSchema: (tables: object) => unknown;
}

interface Keyring {
  Keyrings: new (component: object) => object;
}

interface Ask {
  askValidator: () => { json: unknown };
  askedValidator: () => { json: unknown };
}

interface Read {
  readValidator: () => { json: unknown };
  readAnswerValidator: () => { json: unknown };
}

// The endpoints' modules import the component's two modules, which `tools/generate.ts` may not have
// built yet. No validator runs either, so they load empty.
const unbuilt = {
  name: "unbuilt-engine",
  enforce: "pre" as const,
  resolveId: (source: string): string | undefined =>
    /\/dist\/wasm\/(sequence|seal)\.js$/.test(source) ? "\0engine" : undefined,
  load: (id: string): string | undefined => (id === "\0engine" ? 'export default "";' : undefined),
};

const load = async <T>(path: string): Promise<T> =>
  (
    await runnerImport<T>(resolve(packageRoot, path), {
      plugins: [unbuilt],
      configFile: false,
      logLevel: "silent",
      root: packageRoot,
    })
  ).module;

const { defineEmbedded } = await load<Server>("src/server.ts");
const { defineEmbeddedSchema } = await load<Schema>("src/schema.ts");
const { readValidator, readAnswerValidator } = await load<Read>("src/lib/read.ts");
const { Pull } = await load<typeof Pulls>("src/server/pull.ts");
const { pushReturnsValidator } = await load<typeof Push>("src/server/push.ts");
const answers: Record<string, () => object> = {
  push: pushReturnsValidator,
};

// The endpoints' validators do not depend on the component or the application's tables.
const embedded = defineEmbedded({ component: {}, modules: {}, schema: defineEmbeddedSchema({}) });

const exported = (served: object, endpoint: string, name = "exportArgs"): string => {
  const registered: unknown = Reflect.get(served, endpoint);
  const method: unknown =
    typeof registered === "function" ? Reflect.get(registered, name) : undefined;
  if (typeof method !== "function") throw new Error(`${endpoint} exports no ${name}`);
  const text: unknown = Reflect.apply(method, registered, []);
  if (typeof text !== "string") throw new Error(`${endpoint}.${name} is not JSON text`);
  return text;
};

const validators: Record<string, string> = {};
for (const endpoint of endpoints) {
  validators[`${endpoint}Args`] = exported(embedded, endpoint);
  const answer = answers[endpoint];
  if (answer === undefined) throw new Error(`${endpoint} declares no answer validator`);
  validators[`${endpoint}Returns`] = JSON.stringify(Reflect.get(answer(), "json"));
}
// docs/spec/sync/keys.yaml, Module: a device calls these beside the endpoints. The component
// reaches their handlers alone, so their validators are the same in every application.
const { Keyrings } = await load<Keyring>("src/keyrings/keyrings.ts");
const keyrings = new Keyrings({});
for (const endpoint of ["append", "join", "reads"]) {
  const path = `_embedded/keyrings:${endpoint}`;
  validators[`${path}Args`] = exported(keyrings, endpoint);
  validators[`${path}Returns`] = exported(keyrings, endpoint, "exportReturns");
}
// docs/spec/sync/pages.yaml, Transport
const pulls = new Pull({});
for (const [module, endpoint] of [
  ["identity", "identity"],
  ["wire", "contract"],
  ["lookup", "lookup"],
  ["peers", "status"],
  ["peers", "markers"],
  ["peers", "directory"],
  ["peers", "homes"],
] as const) {
  const name = module === "peers" ? endpoint : "read";
  const path = `_embedded/${module}:${name}`;
  validators[`${path}Args`] = exported(pulls, endpoint);
  validators[`${path}Returns`] = exported(pulls, endpoint, "exportReturns");
}
// docs/spec/mutations/admission.yaml, Asked
const { askValidator, askedValidator } = await load<Ask>("src/lib/write.ts");
validators["_embedded/writer:askArgs"] = JSON.stringify(askValidator().json);
validators["_embedded/writer:askReturns"] = JSON.stringify(askedValidator().json);
// docs/spec/sync/pages.yaml, Transport: every query's read takes and answers these beside its own
// arguments, so the wire digests them as an endpoint's.
validators.readArgs = JSON.stringify(readValidator().json);
validators.readReturns = JSON.stringify(readAnswerValidator().json);
process.stdout.write(JSON.stringify(validators));
